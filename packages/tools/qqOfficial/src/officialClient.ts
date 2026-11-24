import { AsyncLocalStorage } from "node:async_hooks";
import { createHash } from "node:crypto";
import { lookup } from "node:dns/promises";
import { isIP } from "node:net";
import { extname, posix } from "node:path";
import type { ToolFiles } from "@coda/tools-scaffold/runtime";
import { fetchOfficialAccessToken } from "./officialAuth";
import type {
  AutoReplyTrigger,
  NormalizedOfficialChatType,
  OfficialAttachmentItem,
  OfficialChatSummary,
  OfficialChatType,
  OfficialMessageItem,
  QqOfficialConfig,
  QqReplyPolicy,
  StickerReplyRule,
} from "./officialTypes";

// 群/子频道被 @ 时（单聊与频道私信沿用）按被@回复概率抽样；未 @ 的群或子频道消息只有会话 ID 在白名单内才按主动回复概率抽样。
export function decideAutoReply(
  policy: QqReplyPolicy,
  message: { targetId: string; mentionedBot: boolean },
  roll = Math.random() * 100,
): AutoReplyTrigger | undefined {
  if (message.mentionedBot) {
    return roll < policy.autoReplyProbability ? "mention" : undefined;
  }
  if (!policy.proactiveGroupWhitelist.includes(message.targetId)) return undefined;
  return roll < policy.proactiveReplyProbability ? "proactive" : undefined;
}

const replyTurnStorage = new AsyncLocalStorage<{ sentChatKeys: Set<string> }>();

function readHostOfficialConfig(): Record<string, unknown> | undefined {
  const reader = (globalThis as Record<string, unknown>).__codaReadToolConfig;
  if (typeof reader !== "function") return undefined;
  const raw = (reader as (name: string) => Record<string, unknown> | undefined)("qqOfficial");
  return raw && typeof raw === "object" ? raw : undefined;
}

function clampProbability(value: unknown, fallback: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  const rounded = Math.round(value);
  return rounded >= 0 && rounded <= 100 ? rounded : fallback;
}

function normalizeStickerReplyRules(value: unknown, fallback: StickerReplyRule[]): StickerReplyRule[] {
  if (!Array.isArray(value)) return fallback;
  const rules: StickerReplyRule[] = [];
  for (const entry of value.slice(0, 50)) {
    if (!entry || typeof entry !== "object") continue;
    const raw = entry as Record<string, unknown>;
    const groupId = typeof raw.groupId === "string" ? raw.groupId.trim() : "";
    const senderId = typeof raw.senderId === "string" ? raw.senderId.trim() : "";
    const imagePath = typeof raw.imagePath === "string" ? raw.imagePath.trim() : "";
    if (!groupId || groupId.length > 128 || !senderId || senderId.length > 128 || !imagePath || imagePath.length > 1024) continue;
    const cooldown = typeof raw.cooldownSeconds === "number" && Number.isInteger(raw.cooldownSeconds)
      ? Math.min(86400, Math.max(0, raw.cooldownSeconds))
      : 30;
    rules.push({
      enabled: raw.enabled !== false,
      groupId,
      senderId,
      imagePath,
      cooldownSeconds: cooldown,
    });
  }
  return rules;
}

function normalizeWhitelist(value: unknown, fallback: string[]): string[] {
  if (!Array.isArray(value)) return fallback;
  const items = value
    .filter((entry): entry is string => typeof entry === "string")
    .map(entry => entry.trim())
    .filter(entry => entry.length > 0 && entry.length <= 128 && !/\s/.test(entry));
  return [...new Set(items)].slice(0, 200);
}

const secretPatterns: RegExp[] = [
  /\bsk-[A-Za-z0-9_-]{16,}\b/g,
  /\bgh[pousr]_[A-Za-z0-9]{20,}\b/g,
  /\bAKIA[0-9A-Z]{16}\b/g,
  /\bxox[baprs]-[A-Za-z0-9-]{16,}\b/g,
  /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9._-]{10,}\.[A-Za-z0-9._-]{10,}\b/g,
];

function maskSecretToken(token: string): string {
  const value = String(token ?? "");
  if (value.length <= 10) return "***";
  return `${value.slice(0, 6)}…${value.slice(-2)}（已隐藏 ${value.length} 字符）`;
}

export function redactSensitiveText(input: string, enabled = true): { text: string; redactedCount: number } {
  const source = String(input ?? "");
  if (!enabled || !source) return { text: source, redactedCount: 0 };

  let redactedCount = 0;
  let output = source.replace(
    /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----/g,
    () => {
      redactedCount += 1;
      return "[私钥内容已隐藏]";
    },
  );

  output = output.replace(/\b(Bearer\s+)([A-Za-z0-9._~+/=-]{16,})/gi, (whole, prefix: string, secret: string) => {
    void whole;
    redactedCount += 1;
    return `${prefix}${maskSecretToken(secret)}`;
  });

  for (const pattern of secretPatterns) {
    output = output.replace(pattern, matched => {
      redactedCount += 1;
      return maskSecretToken(matched);
    });
  }

  return { text: output, redactedCount };
}

const outboundLeadingThinkTagPattern = /^\s*<(?:think|thinking|thought)\b[^>]*>/i;
const outboundAnyThinkTagPattern = /<(\/?)(?:think|thinking|thought)\b[^>]*>/gi;
const outboundVetHeaderPattern = /^\s*vet_context:\s*\r?\n\s*-/i;
const outboundVetLinePattern = /^\s*(?:vet_context:|-\s*(?:Current time|Sender|Message|Context|Group rule|User|Target|Trigger|Tone|Goal|Rule|Constraint|Note|History|Status|Intent|Check)\b|"[^"\n]+"\s*(?:->.*)?$|(?:Let's|Keep it|Wait|Actually|Maybe|Hmm|Draft|Option \d|Final (?:reply|response)|Nice[!., ]|Good[!., ]|Looks good|Fits the|Short,\s*natural|Make it|Avoid|Remember|Ensure|Check|Since|The user|The sender|They said|We should|I should|I'll|I will)\b)/i;

// 自动回复出站兜底清洗：即使宿主或上游反代未剥离 `<thought>` / `<thinking>` 标签或 `vet_context:` 思考前缀，也绝不外发到 QQ。
export function stripOutboundReplyThinking(rawText: string): string {
  if (!rawText) return "";
  let rest = rawText;

  while (outboundLeadingThinkTagPattern.test(rest)) {
    outboundAnyThinkTagPattern.lastIndex = 0;
    let depth = 0;
    let blockEnd = -1;
    for (const match of rest.matchAll(outboundAnyThinkTagPattern)) {
      const idx = match.index ?? 0;
      const isClose = match[1] === "/";
      if (!isClose) depth += 1;
      else if (depth > 0) {
        depth -= 1;
        if (depth === 0) {
          blockEnd = idx + match[0].length;
          break;
        }
      }
    }
    if (blockEnd < 0) return "";
    rest = rest.slice(blockEnd);
  }

  if (outboundVetHeaderPattern.test(rest)) {
    const seamPatterns = [
      /([A-Za-z]{2,}[.!?:])([\u3400-\u9fff\uf900-\ufaff「『（【《“‘…—~～！？])/g,
      /([a-z]{2,}[.!?])([A-Z][a-z]{1,20}\b)/g,
    ];
    let bestSplit = -1;
    for (const pattern of seamPatterns) {
      for (const match of rest.matchAll(pattern)) {
        const splitIdx = (match.index ?? 0) + match[1]!.length;
        const lineStart = rest.lastIndexOf("\n", splitIdx - 1) + 1;
        const prefix = rest.slice(lineStart, splitIdx);
        let quotes = 0;
        for (let i = 0; i < prefix.length; i++) {
          if (prefix[i] === "\"" && prefix[i - 1] !== "\\") quotes++;
        }
        if (quotes % 2 !== 0) continue;
        const tail = rest.slice(splitIdx).trim();
        if (!tail || tail.split(/\r?\n/).some((line, idx) => idx > 0 && outboundVetLinePattern.test(line))) continue;
        if (splitIdx > bestSplit) bestSplit = splitIdx;
      }
    }
    if (bestSplit > 0) return rest.slice(bestSplit).trim();

    const lines = rest.split(/\r?\n/);
    let end = lines.length - 1;
    while (end >= 0 && !lines[end]!.trim()) end--;
    let replyStart = end + 1;
    for (let i = end; i >= 1; i--) {
      const trimmed = lines[i]!.trim();
      if (!trimmed) break;
      const nonAscii = trimmed.replace(/[\x20-\x7e]/g, "").length;
      if (outboundVetLinePattern.test(trimmed) || (nonAscii === 0 && (trimmed.includes("->") || /:\s*$/.test(trimmed)))) break;
      replyStart = i;
    }
    return replyStart <= end ? lines.slice(replyStart, end + 1).join("\n").trim() : "";
  }

  return rest.trim();
}

interface OutboundSignatureEntry {
  signature: string;
  sentAt: number;
}

const recentSignaturesByChat = new Map<string, OutboundSignatureEntry[]>();
const duplicateWindowMs = 45_000;
const maxTrackedSignatures = 12;

function normalizeSignatureText(text: string): string {
  return text.replace(/\s+/g, " ").trim().toLowerCase();
}

export function checkDuplicateOutbound(chatKey: string, text: string, now = Date.now()): { duplicate: boolean; secondsAgo?: number } {
  const normalized = normalizeSignatureText(text);
  if (!normalized) return { duplicate: false };
  const list = (recentSignaturesByChat.get(chatKey) ?? []).filter(entry => now - entry.sentAt <= duplicateWindowMs);
  recentSignaturesByChat.set(chatKey, list);
  const found = list.find(entry => entry.signature === normalized);
  if (found) {
    return { duplicate: true, secondsAgo: Math.max(1, Math.round((now - found.sentAt) / 1000)) };
  }
  return { duplicate: false };
}

export function recordOutboundSignature(chatKey: string, text: string, now = Date.now()): void {
  const normalized = normalizeSignatureText(text);
  if (!normalized) return;
  if (!recentSignaturesByChat.has(chatKey) && recentSignaturesByChat.size >= 500) {
    const oldestKey = recentSignaturesByChat.keys().next().value;
    if (oldestKey !== undefined) recentSignaturesByChat.delete(oldestKey);
  }
  const list = (recentSignaturesByChat.get(chatKey) ?? []).filter(entry => now - entry.sentAt <= duplicateWindowMs);
  list.push({ signature: normalized, sentAt: now });
  while (list.length > maxTrackedSignatures) list.shift();
  recentSignaturesByChat.set(chatKey, list);
}

interface ProactiveState {
  lastSpokenAt: number;
  consecutiveSkips: number;
  spokenTimestamps: number[];
}

const proactiveStates = new Map<string, ProactiveState>();

export function evaluateProactiveChat(options: {
  chatKey: string;
  unreadCount: number;
  recentMessageCount: number;
  ratePerHour?: number;
  minMessages?: number;
  cooldownMinutes?: number;
  maxPerHour?: number;
  quietStartHour?: number;
  quietEndHour?: number;
  recordOutcome?: "none" | "sent" | "skipped";
}) {
  const now = Date.now();
  if (!proactiveStates.has(options.chatKey) && proactiveStates.size >= 500) {
    const oldestKey = proactiveStates.keys().next().value;
    if (oldestKey !== undefined) proactiveStates.delete(oldestKey);
  }
  const state = proactiveStates.get(options.chatKey) ?? {
    lastSpokenAt: 0,
    consecutiveSkips: 0,
    spokenTimestamps: [],
  };
  state.spokenTimestamps = state.spokenTimestamps.filter(ts => now - ts <= 3_600_000);

  if (options.recordOutcome === "sent") {
    state.lastSpokenAt = now;
    state.consecutiveSkips = 0;
    state.spokenTimestamps.push(now);
    proactiveStates.set(options.chatKey, state);
    return { shouldSpeak: false, reason: "已记录本次主动发言并进入冷却", state };
  }
  if (options.recordOutcome === "skipped") {
    state.consecutiveSkips += 1;
    proactiveStates.set(options.chatKey, state);
    return { shouldSpeak: false, reason: `已记录跳过（连续跳过 ${state.consecutiveSkips} 次）`, state };
  }

  const currentHour = new Date(now).getHours();
  if (options.quietStartHour !== undefined && options.quietEndHour !== undefined) {
    const start = options.quietStartHour;
    const end = options.quietEndHour;
    const inQuiet = start <= end
      ? currentHour >= start && currentHour < end
      : currentHour >= start || currentHour < end;
    if (inQuiet) {
      return { shouldSpeak: false, reason: `当前处于免打扰时段（${start}:00 - ${end}:00）`, probability: 0 };
    }
  }

  const minMessages = options.minMessages ?? 3;
  if (options.recentMessageCount < minMessages && options.unreadCount < minMessages) {
    return { shouldSpeak: false, reason: `近期消息数不足（需至少 ${minMessages} 条）`, probability: 0 };
  }

  const cooldownMs = (options.cooldownMinutes ?? 20) * 60_000;
  if (state.lastSpokenAt > 0 && now - state.lastSpokenAt < cooldownMs) {
    const remainMin = Math.ceil((cooldownMs - (now - state.lastSpokenAt)) / 60_000);
    return { shouldSpeak: false, reason: `冷却中（还需 ${remainMin} 分钟）`, probability: 0 };
  }

  const maxPerHour = options.maxPerHour ?? 2;
  if (state.spokenTimestamps.length >= maxPerHour) {
    return { shouldSpeak: false, reason: `已达到每小时主动发言上限（${maxPerHour} 次）`, probability: 0 };
  }

  const rate = options.ratePerHour ?? 1.2;
  const elapsedHours = state.lastSpokenAt > 0 ? Math.min((now - state.lastSpokenAt) / 3_600_000, 2) : 0.5;
  const backoffFactor = Math.pow(0.75, Math.min(state.consecutiveSkips, 6));
  const probability = Number(Math.min(0.85, (1 - Math.exp(-rate * elapsedHours)) * backoffFactor).toFixed(3));
  const roll = Number(Math.random().toFixed(3));
  const shouldSpeak = roll < probability;

  proactiveStates.set(options.chatKey, state);
  return {
    shouldSpeak,
    probability,
    roll,
    unreadCount: options.unreadCount,
    recentMessageCount: options.recentMessageCount,
    reason: shouldSpeak ? "满足主动冒泡条件" : "泊松采样未命中，建议继续潜水",
  };
}

function formatTimestamp(ms: number): string {
  const date = new Date(ms);
  const pad = (num: number) => String(num).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function normalizeChatType(chatType?: OfficialChatType): NormalizedOfficialChatType {
  if (!chatType || chatType === "group") return "group";
  if (chatType === "private" || chatType === "c2c") return "c2c";
  if (chatType === "channel") return "channel";
  return "dms";
}

function isPrivateOrReservedIp(address: string): boolean {
  const normalized = address.toLowerCase().replace(/^\[|\]$/g, "");
  if (normalized.startsWith("::ffff:")) {
    const mapped = normalized.slice(7);
    if (isIP(mapped) === 4) return isPrivateOrReservedIp(mapped);
    const hexMatch = /^([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(mapped);
    if (hexMatch) {
      const hi = parseInt(hexMatch[1]!, 16);
      const lo = parseInt(hexMatch[2]!, 16);
      const ipv4 = `${(hi >> 8) & 0xff}.${hi & 0xff}.${(lo >> 8) & 0xff}.${lo & 0xff}`;
      return isPrivateOrReservedIp(ipv4);
    }
    return true;
  }
  const family = isIP(normalized);
  if (family === 4) {
    const parts = normalized.split(".").map(Number);
    const [a = 0, b = 0] = parts;
    if (
      a === 0 ||
      a === 10 ||
      a === 127 ||
      (a === 100 && b >= 64 && b <= 127) ||
      (a === 169 && b === 254) ||
      (a === 172 && b >= 16 && b <= 31) ||
      (a === 192 && b === 168) ||
      (a === 198 && (b === 18 || b === 19)) ||
      a >= 224
    ) {
      return true;
    }
    return false;
  }
  if (family === 6) {
    if (
      normalized === "::1" ||
      normalized === "::" ||
      /^f[cd][0-9a-f]{2}:/.test(normalized) ||
      /^fe[89ab][0-9a-f]:/.test(normalized) ||
      /^ff[0-9a-f]{2}:/.test(normalized)
    ) {
      return true;
    }
    return false;
  }
  return true;
}

async function assertSafeAttachmentUrl(rawUrl: string, signal?: AbortSignal): Promise<string> {
  const normalized = rawUrl.startsWith("//") ? `https:${rawUrl}` : rawUrl;
  let parsed: URL;
  try {
    parsed = new URL(normalized);
  } catch {
    throw new Error("无效的图片 URL");
  }
  if (parsed.protocol !== "https:") {
    throw new Error("仅允许下载 HTTPS 图片链接");
  }
  if (parsed.username || parsed.password) {
    throw new Error("图片链接不允许包含认证凭据");
  }
  const host = parsed.hostname.toLowerCase().replace(/^\[|\]$/g, "");
  if (host === "localhost" || host.endsWith(".local") || host.endsWith(".internal")) {
    throw new Error("禁止访问本机或内网地址");
  }
  if (isIP(host)) {
    if (isPrivateOrReservedIp(host)) throw new Error("禁止访问本机或内网 IP 地址");
    return parsed.toString();
  }
  signal?.throwIfAborted();
  const records = await lookup(host, { all: true });
  if (!records.length || records.some(record => isPrivateOrReservedIp(record.address))) {
    throw new Error("目标图片域名解析包含受限或内网地址，已拒绝访问");
  }
  return parsed.toString();
}

type MentionClassification = "mention" | "nonMention" | "unknownMention";

interface QueuedReplySlot {
  item: OfficialMessageItem;
  trigger: AutoReplyTrigger;
  cancelled: boolean;
}

interface DispatchRecord {
  classification: MentionClassification;
  state: "none" | "queued" | "started" | "cancelled";
  roll: number;
  slot?: QueuedReplySlot;
  groupImageTask?: Promise<void>;
}

interface ChatRingBuffer {
  chatKey: string;
  chatType: NormalizedOfficialChatType;
  targetId: string;
  guildId?: string;
  items: OfficialMessageItem[];
  seenIds: Set<string>;
  unreadIds: Set<string>;
  lastInboundMsgId?: string;
  lastInboundAt?: number;
  seqByMsgId: Map<string, number>;
  dispatchRecords: Map<string, DispatchRecord>;
}

const maxBufferedPerChat = 500;
export const passiveGroupContextLimit = 30;
const defaultActiveReadLimit = 30;
const defaultFilteredReadLimit = 100;
const maxReadLimit = 200;
const botStateTimeoutMs = 3_500;
const botStateNegativeTtlMs = 10 * 60_000;

// QQ 官方网关 Intents 位掩码：
// 1 << 25: GROUP_AND_C2C_EVENT（群聊与 C2C 单聊事件）
// 1 << 30: PUBLIC_GUILD_MESSAGES（公域频道 @ 消息事件）
// 1 << 12: DIRECT_MESSAGE（频道私信事件）
// 1 << 0 : GUILDS（频道基础事件）
const intentGroupAndC2c = 1 << 25;
const intentPublicGuild = (1 << 30) | (1 << 12) | (1 << 0);
const intentCandidates = [
  intentGroupAndC2c | intentPublicGuild,
  intentGroupAndC2c,
  intentPublicGuild,
];

interface GatewayPayload {
  op: number;
  s?: number;
  t?: string;
  d?: unknown;
}

export interface QqOfficialInboundEvent {
  item: OfficialMessageItem;
  trigger: AutoReplyTrigger;
  recentContext?: OfficialMessageItem[];
  sendReply: (text: string, options?: { intermediate?: boolean }) => Promise<void>;
}

type InboundHandler = (event: QqOfficialInboundEvent) => void | Promise<void>;

type GroupImageIngestHandler = (input: {
  pluginName: "qqOfficial";
  bytes: Uint8Array;
  rawNameOrUrl?: string;
  contentType?: string;
  hint?: {
    chatType?: string;
    isMface?: boolean;
    subType?: number;
    summary?: string;
    filename?: string;
    width?: number;
    height?: number;
  };
  signal?: AbortSignal;
}) => Promise<{ savedPath: string; category: "sticker" | "tmp" | "custom"; byteLength: number }>;

type ImageClassifierHandler = (input: {
  bytes: Uint8Array;
  contentType?: string;
  hint?: {
    chatType?: string;
    isMface?: boolean;
    subType?: number;
    summary?: string;
    filename?: string;
    width?: number;
    height?: number;
  };
  signal?: AbortSignal;
}) => Promise<"sticker" | "tmp">;

function getGlobalInboundHandler(): InboundHandler | undefined {
  const fn = (globalThis as Record<string, unknown>).__codaQqOfficialInboundHandler;
  return typeof fn === "function" ? (fn as InboundHandler) : undefined;
}

function getGlobalGroupImageIngestHandler(): GroupImageIngestHandler | undefined {
  const fn = (globalThis as Record<string, unknown>).__codaQqIngestGroupImage;
  return typeof fn === "function" ? (fn as GroupImageIngestHandler) : undefined;
}

function getGlobalImageClassifierHandler(): ImageClassifierHandler | undefined {
  const fn = (globalThis as Record<string, unknown>).__codaQqClassifyImage;
  return typeof fn === "function" ? (fn as ImageClassifierHandler) : undefined;
}

function parseTimeBoundary(raw: string, label: string, endOfDay = false): number {
  const trimmed = raw.trim();
  if (!trimmed) throw new Error(`${label} 不能为空`);

  const validateCalendarDate = (year: number, month: number, day: number) => {
    if (month < 1 || month > 12 || day < 1 || day > 31) {
      throw new Error(`${label} 日期无效：${trimmed}`);
    }
    const probe = new Date(Date.UTC(year, month - 1, day));
    if (probe.getUTCFullYear() !== year || probe.getUTCMonth() !== month - 1 || probe.getUTCDate() !== day) {
      throw new Error(`${label} 日期无效：${trimmed}`);
    }
  };

  const localDateOnly = /^(\d{4})-(\d{2})-(\d{2})$/.exec(trimmed);
  if (localDateOnly) {
    const year = Number(localDateOnly[1]);
    const month = Number(localDateOnly[2]);
    const day = Number(localDateOnly[3]);
    validateCalendarDate(year, month, day);
    const date = endOfDay
      ? new Date(year, month - 1, day, 23, 59, 59, 999)
      : new Date(year, month - 1, day, 0, 0, 0, 0);
    return date.getTime();
  }

  const isoOrLocal = /^(\d{4})-(\d{2})-(\d{2})[ Tt](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,6}))?)?(?:([Zz])|([+-])(\d{2}):?(\d{2}))?$/.exec(trimmed);
  if (!isoOrLocal) {
    throw new Error(`${label} 时间格式无效，请使用 ISO-8601 或 YYYY-MM-DD HH:mm:ss`);
  }

  const year = Number(isoOrLocal[1]);
  const month = Number(isoOrLocal[2]);
  const day = Number(isoOrLocal[3]);
  const hour = Number(isoOrLocal[4]);
  const minute = Number(isoOrLocal[5]);
  const hasSecond = isoOrLocal[6] !== undefined;
  const hasFraction = isoOrLocal[7] !== undefined;
  const second = hasSecond ? Number(isoOrLocal[6]) : (endOfDay ? 59 : 0);
  const ms = hasFraction
    ? Number(isoOrLocal[7]!.padEnd(3, "0").slice(0, 3))
    : (endOfDay ? 999 : 0);

  validateCalendarDate(year, month, day);
  if (hour < 0 || hour > 23 || minute < 0 || minute > 59 || second < 0 || second > 59) {
    throw new Error(`${label} 时间无效：${trimmed}`);
  }

  const isUtc = isoOrLocal[8] !== undefined;
  const tzSign = isoOrLocal[9];
  if (isUtc || tzSign) {
    let offsetMinutes = 0;
    if (tzSign) {
      const tzHour = Number(isoOrLocal[10]);
      const tzMin = Number(isoOrLocal[11]);
      if (tzHour < 0 || tzHour > 23 || tzMin < 0 || tzMin > 59) {
        throw new Error(`${label} 时区偏移无效：${trimmed}`);
      }
      offsetMinutes = (tzSign === "+" ? 1 : -1) * (tzHour * 60 + tzMin);
    }
    return Date.UTC(year, month - 1, day, hour, minute, second, ms) - offsetMinutes * 60_000;
  }

  return new Date(year, month - 1, day, hour, minute, second, ms).getTime();
}

function hasImageAttachment(attachments: readonly OfficialAttachmentItem[]): boolean {
  return attachments.some(att => att.contentType.startsWith("image/") || /\.(?:png|jpe?g|gif|webp)$/i.test(att.filename));
}

const emptyFiles: ToolFiles = {
  readFile: async () => { throw new Error("自动文本回复不支持读取工作区文件"); },
  access: async () => {},
  stat: async () => { throw new Error("不支持"); },
  readdir: async () => [],
  detectImageMimeType: async () => null,
  writeFile: async () => {},
  mkdir: async () => {},
  rename: async () => {},
  remove: async () => {},
  copyFile: async () => {},
  importImage: async () => { throw new Error("不支持"); },
};

export class OfficialBotConnectionManager {
  private config: QqOfficialConfig;
  private connectionKey = "";
  private ws: WebSocket | null = null;
  private connectingWs: WebSocket | null = null;
  private connectingPromise: Promise<void> | null = null;
  private generation = 0;
  private heartbeatTimer: ReturnType<typeof setInterval> | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private reconnectAttempt = 0;
  private intentIndex = 0;
  private live = false;
  private lastError = "";
  private sessionId = "";
  private lastSeq: number | null = null;
  private selfId = "";
  private selfUnionOpenid = "";
  private selfNickname = "QQ官方机器人";
  private cachedToken = "";
  private tokenExpiresAt = 0;
  private chatBuffers = new Map<string, ChatRingBuffer>();
  private readyWaiters = new Set<{ resolve: () => void; reject: (err: Error) => void }>();
  private ingestQueues = new Map<string, Promise<void>>();
  private replyQueues = new Map<string, Promise<void>>();
  private lastOutboundAtByChat = new Map<string, number>();
  private stickerReplySentAt = new Map<string, number>();
  private stickerReplyMessageIds = new Set<string>();
  private groupBotMemberIds = new Map<string, string>();
  private groupBotMemberFailedUntil = new Map<string, number>();
  private groupBotMemberInflight = new Map<string, Promise<string | undefined>>();

  constructor(config: QqOfficialConfig) {
    this.config = config;
    this.connectionKey = this.computeKey(config);
  }

  private computeKey(config: QqOfficialConfig): string {
    return `${config.appId.trim()}|${config.appSecret.trim()}|${config.sandbox ? "sandbox" : "prod"}`;
  }

  hasCredentials(): boolean {
    return Boolean(this.config.appId.trim() && this.config.appSecret.trim());
  }

  getConfig(): QqOfficialConfig {
    return this.getEffectiveConfig();
  }

  getEffectiveConfig(): QqOfficialConfig {
    const saved = readHostOfficialConfig();
    if (!saved) return this.config;
    return {
      ...this.config,
      ownerOpenid: typeof saved.ownerOpenid === "string" ? saved.ownerOpenid.trim() : this.config.ownerOpenid,
      modelId: typeof saved.modelId === "string" ? saved.modelId.trim() : this.config.modelId,
      redactSecrets: typeof saved.redactSecrets === "boolean" ? saved.redactSecrets : this.config.redactSecrets,
      readOnly: typeof saved.readOnly === "boolean" ? saved.readOnly : this.config.readOnly,
      autoReplyProbability: clampProbability(saved.autoReplyProbability, this.config.autoReplyProbability),
      proactiveReplyProbability: clampProbability(saved.proactiveReplyProbability, this.config.proactiveReplyProbability),
      proactiveGroupWhitelist: normalizeWhitelist(saved.proactiveGroupWhitelist, this.config.proactiveGroupWhitelist),
      stickerReplyRules: normalizeStickerReplyRules(saved.stickerReplyRules, this.config.stickerReplyRules),
    };
  }

  updateConfig(nextConfig: QqOfficialConfig): void {
    const nextKey = this.computeKey(nextConfig);
    if (nextKey !== this.connectionKey) {
      this.config = nextConfig;
      this.connectionKey = nextKey;
      this.cachedToken = "";
      this.tokenExpiresAt = 0;
      this.intentIndex = 0;
      this.stopConnection();
      if (this.hasCredentials()) this.ensureStarted();
      return;
    }
    this.updateRuntimeConfig(nextConfig);
  }

  // 只替换回复策略，不动凭据与连接。
  updateReplyPolicy(policy: QqReplyPolicy): void {
    this.config = { ...this.config, ...policy };
  }

  // 只替换运行期非连接配置，不动凭据与已建立的网关连接。
  updateRuntimeConfig(nextConfig: QqOfficialConfig): void {
    this.config = {
      ...this.config,
      ownerOpenid: nextConfig.ownerOpenid,
      modelId: nextConfig.modelId,
      redactSecrets: nextConfig.redactSecrets,
      readOnly: nextConfig.readOnly,
      autoReplyProbability: nextConfig.autoReplyProbability,
      proactiveReplyProbability: nextConfig.proactiveReplyProbability,
      proactiveGroupWhitelist: nextConfig.proactiveGroupWhitelist,
      stickerReplyRules: nextConfig.stickerReplyRules,
    };
  }

  private apiBase(): string {
    return this.config.sandbox ? "https://sandbox.api.sgroup.qq.com" : "https://api.sgroup.qq.com";
  }

  async getAccessToken(forceRefresh = false, signal?: AbortSignal): Promise<string> {
    if (!forceRefresh && this.cachedToken && Date.now() < this.tokenExpiresAt - 60_000) {
      return this.cachedToken;
    }
    const { accessToken, expiresInSeconds } = await fetchOfficialAccessToken(
      this.config.appId,
      this.config.appSecret,
      signal,
    );
    this.cachedToken = accessToken;
    this.tokenExpiresAt = Date.now() + expiresInSeconds * 1000;
    return accessToken;
  }

  async apiRequest<T = unknown>(
    method: "GET" | "POST" | "DELETE" | "PUT",
    path: string,
    body?: Record<string, unknown>,
    signal?: AbortSignal,
    retried = false,
  ): Promise<T> {
    signal?.throwIfAborted();
    const token = await this.getAccessToken(false, signal);
    signal?.throwIfAborted();
    const url = `${this.apiBase()}${path}`;
    const response = await fetch(url, {
      method,
      headers: {
        Authorization: `QQBot ${token}`,
        "X-Union-Appid": this.config.appId.trim(),
        "Content-Type": "application/json",
        Accept: "application/json",
      },
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
      signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(20_000)]) : AbortSignal.timeout(20_000),
    });

    if (response.status === 401 && !retried) {
      await this.getAccessToken(true, signal);
      return this.apiRequest<T>(method, path, body, signal, true);
    }

    const text = await response.text();
    let parsed: Record<string, unknown> = {};
    if (text) {
      try {
        parsed = JSON.parse(text) as Record<string, unknown>;
      } catch {
        if (!response.ok) throw new Error(`QQ 官方 API 请求失败（HTTP ${response.status}）：${text.slice(0, 200)}`);
      }
    }

    if (!response.ok) {
      const code = parsed.code !== undefined ? ` (code=${String(parsed.code)})` : "";
      const msg = typeof parsed.message === "string" ? parsed.message : `HTTP ${response.status}`;
      throw new Error(`QQ 官方 API 错误：${msg}${code}`);
    }

    return parsed as T;
  }

  ensureStarted(): void {
    if (!this.hasCredentials()) return;
    if (!this.ws && !this.connectingWs && !this.connectingPromise && !this.reconnectTimer) {
      const task = this.connectGateway().finally(() => {
        if (this.connectingPromise === task) this.connectingPromise = null;
      });
      this.connectingPromise = task;
    }
  }

  stopConnection(): void {
    this.generation += 1;
    this.connectingPromise = null;
    this.reconnectAttempt = 0;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.stopHeartbeat();
    if (this.connectingWs) {
      try { this.connectingWs.close(); } catch {}
      this.connectingWs = null;
    }
    if (this.ws) {
      try { this.ws.close(); } catch {}
      this.ws = null;
    }
    this.live = false;
    this.sessionId = "";
    this.lastSeq = null;
    this.selfId = "";
    this.selfUnionOpenid = "";
    this.selfNickname = "QQ官方机器人";
    this.groupBotMemberIds.clear();
    this.groupBotMemberFailedUntil.clear();
    this.groupBotMemberInflight.clear();
    for (const waiter of this.readyWaiters) {
      waiter.reject(new Error("QQ 官方机器人连接已断开"));
    }
    this.readyWaiters.clear();
  }

  private stopHeartbeat(): void {
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
  }

  private scheduleReconnect(immediate = false): void {
    if (!this.hasCredentials() || this.reconnectTimer) return;
    const delayMs = immediate ? 300 : Math.min(1000 * Math.pow(2, this.reconnectAttempt), 30_000);
    if (!immediate) this.reconnectAttempt += 1;
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.ensureStarted();
    }, delayMs);
  }

  private async connectGateway(): Promise<void> {
    if (!this.hasCredentials()) return;
    const generation = this.generation;
    try {
      const token = await this.getAccessToken();
      if (generation !== this.generation) return;
      const gatewayInfo = await this.apiRequest<{ url?: string }>("GET", "/gateway");
      if (generation !== this.generation) return;
      const wsUrl = gatewayInfo.url?.trim() || "wss://api.sgroup.qq.com/websocket/";

      const socket = new WebSocket(wsUrl);
      this.connectingWs = socket;
      let receivedReadyThisSocket = false;

      socket.addEventListener("open", () => {
        if (generation !== this.generation || this.connectingWs !== socket) {
          try { socket.close(); } catch {}
          return;
        }
        this.connectingWs = null;
        this.ws = socket;
      });

      socket.addEventListener("message", event => {
        if (generation !== this.generation || (this.ws !== socket && this.connectingWs !== socket)) return;
        const rawText = typeof event.data === "string"
          ? event.data
          : new TextDecoder().decode(event.data as ArrayBuffer);
        let payload: GatewayPayload;
        try {
          payload = JSON.parse(rawText) as GatewayPayload;
        } catch {
          return;
        }
        if (typeof payload.s === "number") {
          this.lastSeq = payload.s;
        }
        this.handleGatewayPayload(socket, payload, token, () => {
          receivedReadyThisSocket = true;
        });
      });

      socket.addEventListener("close", event => {
        if (generation !== this.generation) return;
        if (this.connectingWs === socket) this.connectingWs = null;
        if (this.ws === socket) {
          this.ws = null;
          this.live = false;
          this.stopHeartbeat();
        }
        // 如果尚未收到 READY 就因意图权限（如 4013/4014/4009）被关闭，自动尝试下一组 Intents
        if (!receivedReadyThisSocket && this.intentIndex + 1 < intentCandidates.length) {
          this.intentIndex += 1;
          this.sessionId = "";
          this.lastSeq = null;
          this.scheduleReconnect(true);
          return;
        }
        if (event.code === 4004 || event.code === 4914 || event.code === 4915) {
          const errMsg = `QQ 官方网关鉴权或机器人状态异常（code=${event.code}）`;
          this.lastError = errMsg;
          for (const waiter of this.readyWaiters) waiter.reject(new Error(errMsg));
          this.readyWaiters.clear();
          return;
        }
        this.scheduleReconnect();
      });

      socket.addEventListener("error", () => {
        if (generation !== this.generation) return;
        this.lastError = "QQ 官方网关 WebSocket 连接异常";
      });
    } catch (error) {
      if (generation !== this.generation) return;
      const msg = error instanceof Error ? error.message : String(error);
      this.lastError = msg;
      for (const waiter of this.readyWaiters) {
        waiter.reject(error instanceof Error ? error : new Error(msg));
      }
      this.readyWaiters.clear();
      if (!/鉴权失败|AppID|AppSecret/.test(msg)) {
        this.scheduleReconnect();
      }
    }
  }

  private handleGatewayPayload(
    socket: WebSocket,
    payload: GatewayPayload,
    token: string,
    onReady: () => void,
  ): void {
    switch (payload.op) {
      case 10: {
        // Hello: 启动心跳并发送 Identify 或 Resume
        const hello = (payload.d && typeof payload.d === "object" ? payload.d : {}) as { heartbeat_interval?: number };
        const interval = Math.max(10_000, Number(hello.heartbeat_interval) || 41_250);
        this.stopHeartbeat();
        this.heartbeatTimer = setInterval(() => {
          if (this.ws === socket && socket.readyState === WebSocket.OPEN) {
            try {
              socket.send(JSON.stringify({ op: 1, d: this.lastSeq }));
            } catch {}
          }
        }, interval);

        if (this.sessionId && this.lastSeq !== null) {
          socket.send(JSON.stringify({
            op: 6,
            d: {
              token: `QQBot ${token}`,
              session_id: this.sessionId,
              seq: this.lastSeq,
            },
          }));
        } else {
          const intents = intentCandidates[this.intentIndex] ?? intentGroupAndC2c;
          socket.send(JSON.stringify({
            op: 2,
            d: {
              token: `QQBot ${token}`,
              intents,
              shard: [0, 1],
              properties: {
                $os: process.platform,
                $browser: "coda-bot",
                $device: "coda-bot",
              },
            },
          }));
        }
        break;
      }
      case 11: {
        // Heartbeat ACK
        this.lastError = "";
        break;
      }
      case 7: {
        // Reconnect requested by server
        try { socket.close(); } catch {}
        break;
      }
      case 9: {
        // Invalid Session
        this.sessionId = "";
        this.lastSeq = null;
        if (this.intentIndex + 1 < intentCandidates.length) {
          this.intentIndex += 1;
        }
        try { socket.close(); } catch {}
        break;
      }
      case 0: {
        // Dispatch Event
        const eventType = String(payload.t ?? "");
        const data = (payload.d && typeof payload.d === "object" ? payload.d : {}) as Record<string, unknown>;
        if (eventType === "READY") {
          onReady();
          this.sessionId = String(data.session_id ?? "");
          const user = (data.user && typeof data.user === "object" ? data.user : {}) as Record<string, unknown>;
          if (user.id) this.selfId = String(user.id);
          if (typeof user.union_openid === "string" && user.union_openid.trim()) {
            this.selfUnionOpenid = user.union_openid.trim();
          }
          if (user.username) this.selfNickname = String(user.username);
          this.live = true;
          this.lastError = "";
          this.reconnectAttempt = 0;
          for (const waiter of this.readyWaiters) waiter.resolve();
          this.readyWaiters.clear();
        } else if (eventType === "RESUMED") {
          onReady();
          this.live = true;
          this.lastError = "";
          this.reconnectAttempt = 0;
          for (const waiter of this.readyWaiters) waiter.resolve();
          this.readyWaiters.clear();
        } else {
          this.handleDispatchEvent(eventType, data);
        }
        break;
      }
    }
  }

  private async resolveGroupBotMemberOpenid(groupOpenid: string): Promise<string | undefined> {
    const cached = this.groupBotMemberIds.get(groupOpenid);
    if (cached) return cached;
    const failedUntil = this.groupBotMemberFailedUntil.get(groupOpenid) ?? 0;
    if (failedUntil > Date.now()) return undefined;
    const existing = this.groupBotMemberInflight.get(groupOpenid);
    if (existing) return existing;

    const expectedGen = this.generation;
    let task: Promise<string | undefined> | undefined;
    task = (async () => {
      try {
        const state = await this.apiRequest<{ member_openid?: unknown }>(
          "GET",
          `/v2/groups/${encodeURIComponent(groupOpenid)}/bot_state`,
          undefined,
          AbortSignal.timeout(botStateTimeoutMs),
        );
        if (expectedGen !== this.generation) return undefined;
        const memberOpenid = typeof state.member_openid === "string" ? state.member_openid.trim() : "";
        if (memberOpenid) {
          this.groupBotMemberIds.set(groupOpenid, memberOpenid);
          this.groupBotMemberFailedUntil.delete(groupOpenid);
          return memberOpenid;
        }
        this.groupBotMemberFailedUntil.set(groupOpenid, Date.now() + botStateNegativeTtlMs);
        return undefined;
      } catch {
        if (expectedGen === this.generation) {
          this.groupBotMemberFailedUntil.set(groupOpenid, Date.now() + botStateNegativeTtlMs);
        }
        return undefined;
      } finally {
        if (this.groupBotMemberInflight.get(groupOpenid) === task) {
          this.groupBotMemberInflight.delete(groupOpenid);
        }
      }
    })();
    this.groupBotMemberInflight.set(groupOpenid, task);
    return task;
  }

  private parseMentionsAndContent(options: {
    eventType: string;
    chatType: NormalizedOfficialChatType;
    rawContent: string;
    rawMentions: unknown;
    knownSelfIds: ReadonlySet<string>;
    hasGroupBotMemberId: boolean;
  }): { classification: MentionClassification; mentionedBot: boolean; cleanedContent: string } {
    const { eventType, chatType, rawContent, rawMentions, knownSelfIds, hasGroupBotMemberId } = options;
    const mentionList = Array.isArray(rawMentions) ? rawMentions : [];
    const nameById = new Map<string, string>();
    const confirmedHumanIds = new Set<string>();
    let mentionHitSelf = false;
    let hasBotMention = false;

    for (const entry of mentionList) {
      if (!entry || typeof entry !== "object") continue;
      const user = entry as Record<string, unknown>;
      if (user.bot === true) hasBotMention = true;
      const candidateIds = [user.id, user.member_openid, user.user_openid, user.union_openid]
        .filter((val): val is string => typeof val === "string")
        .map(val => val.trim())
        .filter(Boolean);
      const displayName = String(user.username ?? user.nick ?? "").trim();
      for (const id of candidateIds) {
        if (knownSelfIds.has(id)) mentionHitSelf = true;
        if (user.bot === false) confirmedHumanIds.add(id);
        if (displayName && !nameById.has(id)) nameById.set(id, displayName);
      }
    }

    let contentHitSelf = false;
    let hasUnconfirmedContentMention = false;
    const tokenPattern = /<@!?([^<>\s]+)>/g;
    let match: RegExpExecArray | null;
    while ((match = tokenPattern.exec(rawContent)) !== null) {
      const token = match[1]!.trim();
      if (!token || /^(?:all|everyone)$/i.test(token)) continue;
      if (knownSelfIds.has(token)) {
        contentHitSelf = true;
      } else if (!confirmedHumanIds.has(token)) {
        hasUnconfirmedContentMention = true;
      }
    }

    const explicitAtEvent =
      eventType === "GROUP_AT_MESSAGE_CREATE" ||
      eventType === "AT_MESSAGE_CREATE" ||
      chatType === "c2c" ||
      chatType === "dms";
    const confirmedMention = explicitAtEvent || mentionHitSelf || contentHitSelf;
    const unknownMention =
      !confirmedMention &&
      eventType === "GROUP_MESSAGE_CREATE" &&
      !hasGroupBotMemberId &&
      (hasBotMention || hasUnconfirmedContentMention);

    const cleanedContent = rawContent
      .replace(/<qqbot-at-everyone\s*\/?>/gi, "@全体成员")
      .replace(/<@!?([^<>\s]+)>/g, (full, rawToken: string) => {
        const token = rawToken.trim();
        if (/^(?:all|everyone)$/i.test(token)) return "@全体成员";
        if (knownSelfIds.has(token)) return "";
        const name = nameById.get(token);
        return name ? `@${name}` : full;
      })
      .trim();

    return {
      classification: confirmedMention ? "mention" : unknownMention ? "unknownMention" : "nonMention",
      mentionedBot: confirmedMention,
      cleanedContent,
    };
  }

  private handleDispatchEvent(eventType: string, data: Record<string, unknown>): void {
    const supportedEvents = new Set([
      "C2C_MESSAGE_CREATE",
      "GROUP_AT_MESSAGE_CREATE",
      "GROUP_MESSAGE_CREATE",
      "AT_MESSAGE_CREATE",
      "MESSAGE_CREATE",
      "DIRECT_MESSAGE_CREATE",
    ]);
    if (!supportedEvents.has(eventType)) return;

    const messageId = String(data.id ?? "").trim();
    if (!messageId) return;

    const author = (data.author && typeof data.author === "object" ? data.author : {}) as Record<string, unknown>;
    let chatType: NormalizedOfficialChatType = "group";
    let targetId = "";
    let guildId: string | undefined;
    let channelId: string | undefined;
    let senderId = "";

    if (eventType === "C2C_MESSAGE_CREATE") {
      chatType = "c2c";
      senderId = String(author.user_openid ?? author.id ?? "").trim();
      targetId = senderId;
    } else if (eventType === "GROUP_AT_MESSAGE_CREATE" || eventType === "GROUP_MESSAGE_CREATE") {
      chatType = "group";
      targetId = String(data.group_openid ?? "").trim();
      senderId = String(author.member_openid ?? author.id ?? "").trim();
    } else if (eventType === "DIRECT_MESSAGE_CREATE") {
      chatType = "dms";
      guildId = String(data.guild_id ?? "").trim();
      channelId = String(data.channel_id ?? "").trim();
      targetId = guildId || channelId;
      senderId = String(author.id ?? "").trim();
    } else {
      chatType = "channel";
      guildId = String(data.guild_id ?? "").trim();
      channelId = String(data.channel_id ?? "").trim();
      targetId = channelId;
      senderId = String(author.id ?? "").trim();
    }

    if (!targetId) return;
    const chatKey = `${chatType}:${targetId}`;
    const dispatchGen = this.generation;
    const prev = this.ingestQueues.get(chatKey) ?? Promise.resolve();
    const next = prev
      .catch(() => {})
      .then(() => this.processInboundEvent({
        dispatchGen,
        eventType,
        data,
        messageId,
        chatType,
        targetId,
        guildId,
        channelId,
        senderId,
        author,
      }))
      .catch(error => {
        console.error("处理 QQ 官方机器人入站事件失败：", error);
      })
      .finally(() => {
        if (this.ingestQueues.get(chatKey) === next) {
          this.ingestQueues.delete(chatKey);
        }
      });
    this.ingestQueues.set(chatKey, next);
  }

  private async processInboundEvent(context: {
    dispatchGen: number;
    eventType: string;
    data: Record<string, unknown>;
    messageId: string;
    chatType: NormalizedOfficialChatType;
    targetId: string;
    guildId?: string;
    channelId?: string;
    senderId: string;
    author: Record<string, unknown>;
  }): Promise<void> {
    const { dispatchGen, eventType, data, messageId, chatType, targetId, guildId, channelId, senderId, author } = context;
    if (dispatchGen !== this.generation) return;

    const rawText = String(data.content ?? "");
    if (
      eventType === "GROUP_MESSAGE_CREATE" &&
      !this.groupBotMemberIds.has(targetId) &&
      (rawText.includes("<@") || (Array.isArray(data.mentions) && data.mentions.length > 0))
    ) {
      await this.resolveGroupBotMemberOpenid(targetId);
      if (dispatchGen !== this.generation) return;
    }

    const groupBotMemberId = chatType === "group" ? this.groupBotMemberIds.get(targetId) : undefined;
    const knownSelfIds = new Set(
      [this.selfId, this.selfUnionOpenid, groupBotMemberId ?? ""].map(id => id.trim()).filter(Boolean),
    );
    const { classification, mentionedBot, cleanedContent } = this.parseMentionsAndContent({
      eventType,
      chatType,
      rawContent: rawText,
      rawMentions: data.mentions,
      knownSelfIds,
      hasGroupBotMemberId: Boolean(groupBotMemberId),
    });

    const senderName = String(author.username ?? author.nick ?? (senderId ? `用户(${senderId.slice(0, 8)})` : "QQ用户"));
    const rawAttachments = Array.isArray(data.attachments) ? data.attachments : [];
    const attachments: OfficialAttachmentItem[] = [];

    for (const item of rawAttachments) {
      if (!item || typeof item !== "object") continue;
      const att = item as Record<string, unknown>;
      const rawUrl = String(att.url ?? "").trim();
      if (!rawUrl) continue;
      const fullUrl = rawUrl.startsWith("//") ? `https:${rawUrl}` : rawUrl.startsWith("http") ? rawUrl : `https://${rawUrl}`;
      attachments.push({
        contentType: String(att.content_type ?? "application/octet-stream"),
        filename: String(att.filename ?? "attachment"),
        url: fullUrl,
        ...(typeof att.width === "number" ? { width: att.width } : {}),
        ...(typeof att.height === "number" ? { height: att.height } : {}),
        ...(typeof att.size === "number" ? { size: att.size } : {}),
      });
    }

    const attachmentNotes = attachments.map(att =>
      att.contentType.startsWith("image/") ? `[图片:${att.filename} url=${att.url}]` : `[附件:${att.filename} url=${att.url}]`,
    );
    const fallbackText = mentionedBot && (chatType === "group" || chatType === "channel")
      ? `@${this.selfNickname || "Coda"}`
      : "[空消息]";
    const text = [cleanedContent, ...attachmentNotes].filter(Boolean).join(" ") || fallbackText;
    const parsedTime = typeof data.timestamp === "string" ? Date.parse(data.timestamp) : NaN;
    const timestamp = Number.isFinite(parsedTime) ? parsedTime : Date.now();
    const effectiveConfig = this.getEffectiveConfig();
    const ownerOpenid = effectiveConfig.ownerOpenid.trim();

    const item: OfficialMessageItem = {
      messageId,
      chatKey: `${chatType}:${targetId}`,
      chatType,
      targetId,
      ...(guildId ? { guildId } : {}),
      ...(channelId ? { channelId } : {}),
      senderId,
      senderName,
      isOwner: Boolean(ownerOpenid && senderId === ownerOpenid),
      isSelf: Boolean(senderId && knownSelfIds.has(senderId)),
      mentionedBot,
      timestamp,
      timeText: formatTimestamp(timestamp),
      text,
      attachments,
      eventType,
    };

    const buffer = this.getOrCreateBuffer(chatType, targetId, guildId);
    if (buffer.seenIds.has(messageId)) {
      const existingRecord = buffer.dispatchRecords.get(messageId);
      if (!existingRecord || existingRecord.classification === "mention" || classification !== "mention") {
        return;
      }
      this.maybeSendStickerReply(item);
      const existingIdx = buffer.items.findIndex(entry => entry.messageId === messageId);
      let mergedItem = item;
      if (existingIdx >= 0) {
        const prevItem = buffer.items[existingIdx]!;
        const hasSavedNotes = prevItem.attachments.some(att => Boolean(att.savedPath));
        mergedItem = {
          ...item,
          attachments: hasSavedNotes ? prevItem.attachments : item.attachments,
          text: hasSavedNotes
            ? [
                cleanedContent,
                ...prevItem.attachments.map(att => {
                  const prefix = att.contentType.startsWith("image/") ? "图片" : "附件";
                  const savedNote = att.savedPath ? ` saved=${att.savedPath}` : "";
                  return `[${prefix}:${att.filename} url=${att.url}${savedNote}]`;
                }),
              ].filter(Boolean).join(" ") || fallbackText
            : item.text,
        };
        buffer.items[existingIdx] = mergedItem;
      }
      existingRecord.classification = "mention";
      if (mergedItem.isSelf || effectiveConfig.readOnly) {
        if (existingRecord.slot && existingRecord.state === "queued") {
          existingRecord.slot.cancelled = true;
          existingRecord.state = "cancelled";
        }
        return;
      }
      const upgradedTrigger = decideAutoReply(effectiveConfig, { targetId, mentionedBot: true }, existingRecord.roll);
      if (existingRecord.state === "queued" && existingRecord.slot) {
        if (upgradedTrigger === "mention") {
          existingRecord.slot.trigger = "mention";
          existingRecord.slot.item = mergedItem;
        } else {
          existingRecord.slot.cancelled = true;
          existingRecord.state = "cancelled";
        }
      } else if (existingRecord.state === "none" && upgradedTrigger === "mention" && getGlobalInboundHandler()) {
        if (!existingRecord.groupImageTask && chatType === "group" && hasImageAttachment(mergedItem.attachments)) {
          existingRecord.groupImageTask = this.silentlyIngestGroupImages(mergedItem.chatKey, mergedItem.messageId);
        }
        const slot: QueuedReplySlot = { item: mergedItem, trigger: "mention", cancelled: false };
        existingRecord.slot = slot;
        existingRecord.state = "queued";
        this.enqueueAutoReply(existingRecord, existingRecord.groupImageTask);
      }
      return;
    }

    buffer.seenIds.add(messageId);
    buffer.items.push(item);
    buffer.unreadIds.add(messageId);
    buffer.lastInboundMsgId = messageId;
    buffer.lastInboundAt = Date.now();
    if (!buffer.seqByMsgId.has(messageId)) {
      buffer.seqByMsgId.set(messageId, 0);
      while (buffer.seqByMsgId.size > maxBufferedPerChat) {
        const oldestMsgId = buffer.seqByMsgId.keys().next().value;
        if (oldestMsgId !== undefined) buffer.seqByMsgId.delete(oldestMsgId);
      }
    }

    while (buffer.items.length > maxBufferedPerChat) {
      const removed = buffer.items.shift();
      if (removed) {
        buffer.unreadIds.delete(removed.messageId);
        buffer.seenIds.delete(removed.messageId);
        buffer.seqByMsgId.delete(removed.messageId);
        buffer.dispatchRecords.delete(removed.messageId);
      }
    }

    const roll = Math.random() * 100;
    const record: DispatchRecord = {
      classification,
      state: "none",
      roll,
    };
    buffer.dispatchRecords.set(messageId, record);

    if (item.isSelf) return;
    this.maybeSendStickerReply(item);
    // 未觸發回覆的普通群聊訊息只留在本機環形緩衝，不觸發後台模型請求、記憶壓縮或圖片視覺分析。
    if (effectiveConfig.readOnly || classification === "unknownMention") return;
    const trigger = decideAutoReply(effectiveConfig, item, roll);
    if (trigger && getGlobalInboundHandler()) {
      const groupImageTask = chatType === "group" && hasImageAttachment(attachments)
        ? this.silentlyIngestGroupImages(item.chatKey, item.messageId)
        : undefined;
      record.groupImageTask = groupImageTask;
      const slot: QueuedReplySlot = { item, trigger, cancelled: false };
      record.slot = slot;
      record.state = "queued";
      this.enqueueAutoReply(record, groupImageTask);
    }
  }

  // 命中自动回表情规则时直接回一张图：同一条消息只发一次，并按规则的冷却时间限频。失败只记日志，不影响后面的自动回复。
  private maybeSendStickerReply(item: OfficialMessageItem): void {
    if (item.chatType !== "group" || item.isSelf) return;
    const config = this.getEffectiveConfig();
    if (config.readOnly) return;
    const rules = config.stickerReplyRules.filter(rule =>
      rule.enabled && rule.groupId === item.targetId && rule.senderId === item.senderId && rule.imagePath,
    );
    if (rules.length === 0) return;
    if (this.stickerReplyMessageIds.has(item.messageId)) return;
    this.stickerReplyMessageIds.add(item.messageId);
    while (this.stickerReplyMessageIds.size > maxBufferedPerChat * 4) {
      const oldest = this.stickerReplyMessageIds.values().next().value;
      if (oldest === undefined) break;
      this.stickerReplyMessageIds.delete(oldest);
    }

    const now = Date.now();
    const seenKeys = new Set<string>();
    const due = rules.filter(rule => {
      const ruleKey = `${rule.groupId}:${rule.senderId}:${rule.imagePath}`;
      if (seenKeys.has(ruleKey)) return false;
      seenKeys.add(ruleKey);
      const lastSentAt = this.stickerReplySentAt.get(ruleKey) ?? 0;
      return now - lastSentAt >= rule.cooldownSeconds * 1000;
    });
    if (due.length === 0) return;

    const generation = this.generation;
    const files = this.stickerReplyFiles();
    void (async () => {
      for (const rule of due) {
        if (generation !== this.generation) return;
        const ruleKey = `${rule.groupId}:${rule.senderId}:${rule.imagePath}`;
        const lastSentAt = this.stickerReplySentAt.get(ruleKey) ?? 0;
        const attemptAt = Date.now();
        if (attemptAt - lastSentAt < rule.cooldownSeconds * 1000) continue;
        this.stickerReplySentAt.set(ruleKey, attemptAt);
        try {
          await this.sendMessage({
            chatType: "group",
            targetId: item.targetId,
            replyToMessageId: item.messageId,
            imageWorkspacePaths: [rule.imagePath],
          }, files);
        } catch (error) {
          if (this.stickerReplySentAt.get(ruleKey) === attemptAt) {
            if (lastSentAt > 0) this.stickerReplySentAt.set(ruleKey, lastSentAt);
            else this.stickerReplySentAt.delete(ruleKey);
          }
          console.error(`QQ 自动回表情失败（群 ${rule.groupId}）：`, error);
        }
      }
    })();
  }

  // 表情图经宿主绑定会话工作区只读桥接读取，严格遵守工作区与软链边界。
  private stickerReplyFiles(): ToolFiles {
    const missing = async () => { throw new Error("自动回表情只读取配置的表情图"); };
    const readBridge = async (path: string): Promise<Buffer> => {
      const reader = (globalThis as Record<string, unknown>).__codaQqReadBotImage;
      if (typeof reader !== "function") {
        throw new Error("宿主未初始化 QQ 图片读取桥接");
      }
      const bytes = await (reader as (input: { pluginName: "qqOfficial"; imagePath: string }) => Promise<Uint8Array>)({
        pluginName: "qqOfficial",
        imagePath: path,
      });
      return Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
    };
    return {
      readFile: readBridge,
      access: async (path: string) => {
        await readBridge(path);
      },
      stat: missing,
      readdir: missing,
      detectImageMimeType: missing,
      writeFile: missing,
      mkdir: missing,
      rename: missing,
      remove: missing,
      copyFile: missing,
      importImage: missing,
    };
  }

  private async fetchAttachmentBytes(rawUrl: string, signal?: AbortSignal): Promise<{ bytes: Uint8Array; contentType: string; ext: string }> {
    const safeUrl = await assertSafeAttachmentUrl(rawUrl.trim(), signal);
    const response = await fetch(safeUrl, {
      redirect: "error",
      signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(20_000)]) : AbortSignal.timeout(20_000),
    });
    if (!response.ok) {
      throw new Error(`下载 QQ 官方机器人图片附件失败（HTTP ${response.status}）`);
    }
    const contentType = response.headers.get("content-type") ?? "";
    let ext = extname(safeUrl.split("?")[0] ?? "").toLowerCase();
    if (!ext || ext.length > 6) {
      if (contentType.includes("png")) ext = ".png";
      else if (contentType.includes("gif")) ext = ".gif";
      else if (contentType.includes("webp")) ext = ".webp";
      else ext = ".jpg";
    }
    const safeExt = /^\.[a-z0-9]{2,5}$/.test(ext) ? ext : ".jpg";
    const bytes = new Uint8Array(await response.arrayBuffer());
    return { bytes, contentType, ext: safeExt };
  }

  private async silentlyIngestGroupImages(chatKey: string, messageId: string): Promise<void> {
    const ingest = getGlobalGroupImageIngestHandler();
    if (!ingest) return;
    const buffer = this.chatBuffers.get(chatKey);
    const snapshot = buffer?.items.find(entry => entry.messageId === messageId);
    if (!snapshot) return;
    const savedByUrl = new Map<string, { savedPath: string; category?: "sticker" | "tmp" }>();
    for (const att of snapshot.attachments) {
      const isImg = att.contentType.startsWith("image/") || /\.(?:png|jpe?g|gif|webp)$/i.test(att.filename);
      if (!isImg || !att.url || att.savedPath || savedByUrl.has(att.url)) continue;
      try {
        const { bytes, contentType } = await this.fetchAttachmentBytes(att.url);
        const saved = await ingest({
          pluginName: "qqOfficial",
          bytes,
          rawNameOrUrl: att.filename || att.url,
          contentType: contentType || att.contentType,
          hint: {
            chatType: snapshot.chatType,
            filename: att.filename,
            width: att.width,
            height: att.height,
          },
        });
        savedByUrl.set(att.url, {
          savedPath: saved.savedPath,
          ...(saved.category === "sticker" || saved.category === "tmp" ? { category: saved.category } : {}),
        });
      } catch {}
    }
    if (savedByUrl.size === 0) return;
    const applySaved = (target: OfficialMessageItem | undefined) => {
      if (!target) return;
      for (const att of target.attachments) {
        const saved = savedByUrl.get(att.url);
        if (!saved) continue;
        att.savedPath = saved.savedPath;
        if (saved.category) att.category = saved.category;
      }
      const rawContent = target.text.replace(/\s*\[(?:图片|附件):[^\]]*\]/g, "").trim();
      const notes = target.attachments.map(att => {
        const prefix = att.contentType.startsWith("image/") ? "图片" : "附件";
        const savedNote = att.savedPath ? ` saved=${att.savedPath}` : "";
        return `[${prefix}:${att.filename} url=${att.url}${savedNote}]`;
      });
      target.text = [rawContent === "[空消息]" ? "" : rawContent, ...notes].filter(Boolean).join(" ") || "[空消息]";
    };
    const latestBuffer = this.chatBuffers.get(chatKey);
    const liveItem = latestBuffer?.items.find(entry => entry.messageId === messageId);
    const liveSlotItem = latestBuffer?.dispatchRecords.get(messageId)?.slot?.item;
    applySaved(liveItem);
    if (liveSlotItem && liveSlotItem !== liveItem) applySaved(liveSlotItem);
  }

  getRecentContextMessages(
    chatKey: string,
    currentMessageId: string,
    limit = passiveGroupContextLimit,
  ): OfficialMessageItem[] {
    const buffer = this.chatBuffers.get(chatKey);
    if (!buffer || limit <= 0) return [];
    const currentIndex = buffer.items.findIndex(entry => entry.messageId === currentMessageId);
    const preceding = (currentIndex >= 0
      ? buffer.items.slice(0, currentIndex)
      : buffer.items.filter(entry => entry.messageId !== currentMessageId))
      .filter(entry => {
        const clean = entry.text.replace(/\s+/g, " ").trim();
        return Boolean(clean && clean !== "[空消息]");
      });
    return preceding.slice(-limit).map(entry => ({
      ...entry,
      attachments: entry.attachments.map(att => ({ ...att })),
    }));
  }

  private recordSelfOutboundMessage(
    chatType: NormalizedOfficialChatType,
    targetId: string,
    text: string,
    sentMessageId?: string,
  ): void {
    const clean = text.trim();
    if (!clean) return;
    const buffer = this.getOrCreateBuffer(chatType, targetId);
    const messageId = sentMessageId?.trim() || `self-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    if (buffer.seenIds.has(messageId)) return;
    const timestamp = Date.now();
    buffer.seenIds.add(messageId);
    buffer.items.push({
      messageId,
      chatKey: buffer.chatKey,
      chatType,
      targetId,
      ...(buffer.guildId ? { guildId: buffer.guildId } : {}),
      senderId: this.selfId || "self",
      senderName: this.selfNickname || "QQ官方机器人",
      isOwner: false,
      isSelf: true,
      mentionedBot: false,
      timestamp,
      timeText: formatTimestamp(timestamp),
      text: clean,
      attachments: [],
      eventType: "SELF_MESSAGE_SEND",
    });
    while (buffer.items.length > maxBufferedPerChat) {
      const removed = buffer.items.shift();
      if (removed) {
        buffer.unreadIds.delete(removed.messageId);
        buffer.seenIds.delete(removed.messageId);
        buffer.seqByMsgId.delete(removed.messageId);
        buffer.dispatchRecords.delete(removed.messageId);
      }
    }
  }

  private enqueueAutoReply(record: DispatchRecord, beforeReply?: Promise<void>): void {
    const slot = record.slot;
    if (!slot) return;
    const handler = getGlobalInboundHandler();
    if (!handler) {
      record.state = "none";
      record.slot = undefined;
      return;
    }
    const chatKey = slot.item.chatKey;
    const queuedGeneration = this.generation;
    const prev = this.replyQueues.get(chatKey) ?? Promise.resolve();
    const next = prev
      .then(async () => {
        if (beforeReply) await beforeReply.catch(() => {});
        if (slot.cancelled || this.generation !== queuedGeneration) {
          record.state = "cancelled";
          return;
        }
        const latestConfig = this.getEffectiveConfig();
        const activeHandler = getGlobalInboundHandler();
        if (!activeHandler || latestConfig.readOnly) {
          record.state = "cancelled";
          return;
        }
        const latestOwner = latestConfig.ownerOpenid.trim();
        const currentItem: OfficialMessageItem = {
          ...slot.item,
          isOwner: Boolean(latestOwner && slot.item.senderId === latestOwner),
        };
        const currentTrigger = slot.trigger;
        // 被動觸發群聊回覆時按需自動讀取最近 30 條上下文（不含當前觸發訊息）。
        const recentContext = currentItem.chatType === "group"
          ? this.getRecentContextMessages(currentItem.chatKey, currentItem.messageId, passiveGroupContextLimit)
          : undefined;
        record.state = "started";
        const turnStore = { sentChatKeys: new Set<string>() };
        await replyTurnStorage.run(turnStore, () =>
          activeHandler({
            item: currentItem,
            trigger: currentTrigger,
            ...(recentContext ? { recentContext } : {}),
            sendReply: async (replyText: string, replyOptions?: { intermediate?: boolean }) => {
              const trimmed = stripOutboundReplyThinking(replyText);
              if (!trimmed || this.generation !== queuedGeneration || this.getEffectiveConfig().readOnly) return;
              // 若当前回合内模型已主动调用 sendMessage 成功向该会话发送过消息，则不再重复发送最终文本
              if (turnStore.sentChatKeys.has(currentItem.chatKey)) return;
              await this.sendMessage(
                {
                  chatType: currentItem.chatType,
                  targetId: currentItem.targetId,
                  text: trimmed,
                  replyToMessageId: currentItem.messageId,
                  intermediate: replyOptions?.intermediate === true,
                },
                emptyFiles,
              );
            },
          }),
        );
      })
      .catch(error => {
        console.error("处理 QQ 官方机器人入站消息回复失败：", error);
      });
    this.replyQueues.set(chatKey, next);
  }

  private getOrCreateBuffer(chatType: NormalizedOfficialChatType, targetId: string, guildId?: string): ChatRingBuffer {
    const chatKey = `${chatType}:${targetId}`;
    let buffer = this.chatBuffers.get(chatKey);
    if (!buffer) {
      buffer = {
        chatKey,
        chatType,
        targetId,
        ...(guildId ? { guildId } : {}),
        items: [],
        seenIds: new Set(),
        unreadIds: new Set(),
        seqByMsgId: new Map(),
        dispatchRecords: new Map(),
      };
      this.chatBuffers.set(chatKey, buffer);
    } else if (guildId && !buffer.guildId) {
      buffer.guildId = guildId;
    }
    return buffer;
  }

  async waitForConnection(timeoutMs = 15_000, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    if (!this.hasCredentials()) {
      throw new Error("尚未配置 QQ 官方机器人凭据，请在插件设置中扫码授权或填写 AppID 与 AppSecret");
    }
    if (this.live && this.ws?.readyState === WebSocket.OPEN) return;
    this.ensureStarted();
    await new Promise<void>((resolve, reject) => {
      if (signal?.aborted) {
        reject(signal.reason instanceof Error ? signal.reason : new Error("操作已取消"));
        return;
      }
      const timer = setTimeout(() => {
        this.readyWaiters.delete(waiter);
        reject(new Error(this.lastError || "等待 QQ 官方机器人网关连接超时"));
      }, timeoutMs);
      const onAbort = () => {
        clearTimeout(timer);
        this.readyWaiters.delete(waiter);
        reject(new Error("操作已取消"));
      };
      const waiter = {
        resolve: () => {
          clearTimeout(timer);
          signal?.removeEventListener("abort", onAbort);
          resolve();
        },
        reject: (err: Error) => {
          clearTimeout(timer);
          signal?.removeEventListener("abort", onAbort);
          reject(err);
        },
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      this.readyWaiters.add(waiter);
    });
  }

  getBufferSummaries(): OfficialChatSummary[] {
    const summaries: OfficialChatSummary[] = [];
    for (const buffer of this.chatBuffers.values()) {
      const lastItem = buffer.items.at(-1);
      if (!lastItem) continue;
      summaries.push({
        chatKey: buffer.chatKey,
        chatType: buffer.chatType,
        targetId: buffer.targetId,
        ...(buffer.guildId ? { guildId: buffer.guildId } : {}),
        unreadCount: buffer.unreadIds.size,
        totalBuffered: buffer.items.length,
        lastMessageAt: lastItem.timestamp,
        lastSenderName: lastItem.senderName,
        lastPreview: lastItem.text.slice(0, 120),
      });
    }
    return summaries.sort((left, right) => right.lastMessageAt - left.lastMessageAt);
  }

  async getStatus(signal?: AbortSignal, start = true) {
    if (start && this.hasCredentials()) this.ensureStarted();
    if (this.hasCredentials() && !this.selfId) {
      const expectedGen = this.generation;
      try {
        const me = await this.apiRequest<{ id?: string; username?: string; union_openid?: string }>("GET", "/users/@me", undefined, signal);
        if (expectedGen === this.generation) {
          if (me.id) this.selfId = String(me.id);
          if (typeof me.union_openid === "string" && me.union_openid.trim()) {
            this.selfUnionOpenid = me.union_openid.trim();
          }
          if (me.username) this.selfNickname = String(me.username);
        }
      } catch (error) {
        if (expectedGen === this.generation && !this.lastError) {
          this.lastError = error instanceof Error ? error.message : String(error);
        }
      }
    }
    const effectiveConfig = this.getEffectiveConfig();
    const summaries = this.getBufferSummaries();
    const totalUnread = summaries.reduce((sum, item) => sum + item.unreadCount, 0);
    return {
      connected: Boolean(this.live && this.ws?.readyState === WebSocket.OPEN),
      live: this.live,
      appId: this.config.appId.trim() || null,
      sandbox: this.config.sandbox,
      selfId: this.selfId || null,
      selfNickname: this.selfNickname,
      ownerOpenid: effectiveConfig.ownerOpenid.trim() || null,
      modelId: effectiveConfig.modelId.trim() || null,
      readOnly: effectiveConfig.readOnly,
      replyPolicy: {
        autoReplyProbability: effectiveConfig.autoReplyProbability,
        proactiveReplyProbability: effectiveConfig.proactiveReplyProbability,
        proactiveGroupWhitelist: effectiveConfig.proactiveGroupWhitelist,
      },
      lastError: this.lastError || null,
      totalUnread,
      activeChats: summaries.slice(0, 20),
    };
  }

  async listContacts(signal?: AbortSignal) {
    let guilds: { guildId: string; guildName: string; memberCount: number }[] = [];
    if (this.hasCredentials()) {
      try {
        const rawGuilds = await this.apiRequest<Record<string, unknown>[]>("GET", "/users/@me/guilds", undefined, signal);
        if (Array.isArray(rawGuilds)) {
          guilds = rawGuilds.map(item => ({
            guildId: String(item.id ?? ""),
            guildName: String(item.name ?? ""),
            memberCount: Number(item.member_count ?? 0),
          }));
        }
      } catch {}
    }
    const summaries = this.getBufferSummaries();
    return {
      guilds,
      activeGroups: summaries.filter(item => item.chatType === "group"),
      activeC2cUsers: summaries.filter(item => item.chatType === "c2c"),
      activeChannels: summaries.filter(item => item.chatType === "channel" || item.chatType === "dms"),
    };
  }

  readMessages(options: {
    chatType?: OfficialChatType;
    targetId?: string;
    limit?: number;
    unreadOnly?: boolean;
    markRead?: boolean;
    sinceMinutes?: number;
    since?: string;
    until?: string;
    senderQuery?: string;
    keyword?: string;
  }) {
    if (this.hasCredentials()) this.ensureStarted();
    const markRead = options.markRead ?? true;
    let sinceMs: number | undefined;
    if (options.sinceMinutes !== undefined) {
      if (typeof options.sinceMinutes !== "number" || !Number.isInteger(options.sinceMinutes) || options.sinceMinutes < 1 || options.sinceMinutes > 10080) {
        throw new Error("sinceMinutes 必须是 1 到 10080 的整数");
      }
      sinceMs = Date.now() - options.sinceMinutes * 60_000;
    }
    if (options.since !== undefined) {
      const parsedSince = parseTimeBoundary(options.since, "since", false);
      sinceMs = sinceMs !== undefined ? Math.max(sinceMs, parsedSince) : parsedSince;
    }
    const untilMs = options.until !== undefined ? parseTimeBoundary(options.until, "until", true) : undefined;
    if (sinceMs !== undefined && untilMs !== undefined && sinceMs > untilMs) {
      throw new Error("读取时间范围无效：since 不能晚于 until");
    }
    const senderNeedle = options.senderQuery?.trim().toLowerCase() ?? "";
    const keywordNeedle = options.keyword?.trim().toLowerCase() ?? "";
    const hasExplicitFilter = Boolean(options.unreadOnly || sinceMs !== undefined || untilMs !== undefined || senderNeedle || keywordNeedle);
    const defaultLimit = hasExplicitFilter ? defaultFilteredReadLimit : defaultActiveReadLimit;
    let limit = defaultLimit;
    if (options.limit !== undefined) {
      if (typeof options.limit !== "number" || !Number.isInteger(options.limit) || options.limit < 1 || options.limit > maxReadLimit) {
        throw new Error(`limit 必须是 1 到 ${maxReadLimit} 的整数`);
      }
      limit = options.limit;
    }

    const matches = (item: OfficialMessageItem, buffer: ChatRingBuffer) => {
      if (options.unreadOnly && !buffer.unreadIds.has(item.messageId)) return false;
      if (sinceMs !== undefined && item.timestamp < sinceMs) return false;
      if (untilMs !== undefined && item.timestamp > untilMs) return false;
      if (
        senderNeedle &&
        !item.senderName.toLowerCase().includes(senderNeedle) &&
        !item.senderId.toLowerCase().includes(senderNeedle)
      ) {
        return false;
      }
      if (keywordNeedle && !item.text.toLowerCase().includes(keywordNeedle)) return false;
      return true;
    };

    if (!options.targetId?.trim()) {
      const filterChatType = options.chatType ? normalizeChatType(options.chatType) : undefined;
      const summaries = this.getBufferSummaries().filter(summary => !filterChatType || summary.chatType === filterChatType);
      const collected: OfficialMessageItem[] = [];
      for (const summary of summaries) {
        const buffer = this.chatBuffers.get(summary.chatKey);
        if (!buffer) continue;
        for (const item of buffer.items) {
          if (matches(item, buffer)) {
            collected.push(item);
          }
        }
      }
      collected.sort((left, right) => left.timestamp - right.timestamp);
      const selected = collected.slice(-limit);
      if (markRead) {
        for (const item of selected) {
          this.chatBuffers.get(item.chatKey)?.unreadIds.delete(item.messageId);
        }
      }
      return {
        chatSummaries: summaries,
        totalMatched: collected.length,
        truncated: collected.length > selected.length,
        appliedLimit: limit,
        messages: selected,
      };
    }

    const chatType = normalizeChatType(options.chatType);
    const targetId = options.targetId.trim();
    const chatKey = `${chatType}:${targetId}`;
    const buffer = this.chatBuffers.get(chatKey);
    if (!buffer) {
      return {
        chatKey,
        chatType,
        targetId,
        totalBuffered: 0,
        totalMatched: 0,
        truncated: false,
        appliedLimit: limit,
        remainingUnreadCount: 0,
        messages: [] as OfficialMessageItem[],
      };
    }
    const matched = buffer.items.filter(item => matches(item, buffer));
    const selected = matched.slice(-limit);
    if (markRead) {
      for (const item of selected) {
        buffer.unreadIds.delete(item.messageId);
      }
    }
    return {
      chatKey: buffer.chatKey,
      chatType,
      targetId,
      totalBuffered: buffer.items.length,
      totalMatched: matched.length,
      truncated: matched.length > selected.length,
      appliedLimit: limit,
      remainingUnreadCount: buffer.unreadIds.size,
      messages: selected,
    };
  }

  private resolveReplyMsgId(
    chatType: NormalizedOfficialChatType,
    targetId: string,
    explicitReplyId?: string,
  ): { msgId?: string; msgSeq?: number } {
    const buffer = this.getOrCreateBuffer(chatType, targetId);
    if (explicitReplyId?.trim()) {
      const msgId = explicitReplyId.trim();
      const nextSeq = (buffer.seqByMsgId.get(msgId) ?? 0) + 1;
      buffer.seqByMsgId.set(msgId, nextSeq);
      return { msgId, msgSeq: nextSeq };
    }
    if (!buffer.lastInboundMsgId || !buffer.lastInboundAt) return {};
    const msgId = buffer.lastInboundMsgId;
    const usedSeq = buffer.seqByMsgId.get(msgId) ?? 0;
    const ageMs = Date.now() - buffer.lastInboundAt;
    const maxWindowMs = chatType === "c2c" ? 55 * 60_000 : 4.5 * 60_000;
    const maxReplies = chatType === "c2c" ? 4 : 5;
    if (ageMs <= maxWindowMs && usedSeq < maxReplies) {
      const nextSeq = usedSeq + 1;
      buffer.seqByMsgId.set(msgId, nextSeq);
      return { msgId, msgSeq: nextSeq };
    }
    return {};
  }

  async sendMessage(
    options: {
      chatType: OfficialChatType;
      targetId: string;
      text?: string;
      markdown?: boolean;
      replyToMessageId?: string;
      imageWorkspacePaths?: string[];
      intermediate?: boolean;
    },
    files: ToolFiles,
    signal?: AbortSignal,
  ) {
    const effectiveConfig = this.getEffectiveConfig();
    if (effectiveConfig.readOnly) {
      throw new Error("当前 QQ 官方机器人处于只读潜水模式，禁止对外发送消息");
    }
    const chatType = normalizeChatType(options.chatType);
    const targetId = options.targetId.trim();
    if (!targetId) throw new Error("请提供目标会话 ID（targetId：group_openid / user_openid / channel_id / guild_id）");
    const chatKey = `${chatType}:${targetId}`;

    const rawText = String(options.text ?? "").trim();
    const { text: cleanText, redactedCount } = redactSensitiveText(rawText, effectiveConfig.redactSecrets);
    const imagePaths = options.imageWorkspacePaths ?? [];

    if (!cleanText && imagePaths.length === 0) {
      throw new Error("发送内容不能为空（需要提供 text 或 imageWorkspacePaths）");
    }

    if (cleanText) {
      const duplicateCheck = checkDuplicateOutbound(chatKey, cleanText);
      if (duplicateCheck.duplicate) {
        throw new Error(`防复读拦截：相同内容已在 ${duplicateCheck.secondsAgo} 秒前发送到 ${chatKey}，请勿重复刷屏`);
      }
    }

    const messageIds: string[] = [];

    // 发送工作区图片（支持群聊与单聊富媒体上传）
    if (imagePaths.length > 0) {
      if (chatType !== "group" && chatType !== "c2c") {
        throw new Error("当前仅群聊（group）与单聊（c2c）支持直接上传工作区图片文件");
      }
      const uploadEndpoint = chatType === "group" ? `/v2/groups/${encodeURIComponent(targetId)}/files` : `/v2/users/${encodeURIComponent(targetId)}/files`;
      const messageEndpoint = chatType === "group" ? `/v2/groups/${encodeURIComponent(targetId)}/messages` : `/v2/users/${encodeURIComponent(targetId)}/messages`;

      for (const imagePath of imagePaths) {
        const bytes = await files.readFile(imagePath);
        const fileData = Buffer.from(bytes).toString("base64");
        const uploaded = await this.apiRequest<{ file_info?: string }>(
          "POST",
          uploadEndpoint,
          { file_type: 1, file_data: fileData, srv_send_msg: false },
          signal,
        );
        if (!uploaded.file_info) throw new Error(`上传图片失败：未返回 file_info（${imagePath}）`);
        const replyMeta = this.resolveReplyMsgId(chatType, targetId, options.replyToMessageId);
        const sent = await this.apiRequest<{ id?: string }>(
          "POST",
          messageEndpoint,
          {
            msg_type: 7,
            media: { file_info: uploaded.file_info },
            content: " ",
            ...(replyMeta.msgId ? { msg_id: replyMeta.msgId, msg_seq: replyMeta.msgSeq } : {}),
          },
          signal,
        );
        if (sent.id) messageIds.push(String(sent.id));
        replyTurnStorage.getStore()?.sentChatKeys.add(chatKey);
      }
    }

    if (cleanText) {
      const replyMeta = this.resolveReplyMsgId(chatType, targetId, options.replyToMessageId);
      let endpoint = "";
      let body: Record<string, unknown>;

      if (chatType === "group" || chatType === "c2c") {
        endpoint = chatType === "group"
          ? `/v2/groups/${encodeURIComponent(targetId)}/messages`
          : `/v2/users/${encodeURIComponent(targetId)}/messages`;
        body = options.markdown
          ? {
              msg_type: 2,
              markdown: { content: cleanText },
              ...(replyMeta.msgId ? { msg_id: replyMeta.msgId, msg_seq: replyMeta.msgSeq } : {}),
            }
          : {
              msg_type: 0,
              content: cleanText,
              ...(replyMeta.msgId ? { msg_id: replyMeta.msgId, msg_seq: replyMeta.msgSeq } : {}),
            };
      } else {
        endpoint = chatType === "channel"
          ? `/channels/${encodeURIComponent(targetId)}/messages`
          : `/dms/${encodeURIComponent(targetId)}/messages`;
        body = {
          content: cleanText,
          ...(replyMeta.msgId ? { msg_id: replyMeta.msgId } : {}),
        };
      }

      let sent: { id?: string };
      try {
        sent = await this.apiRequest<{ id?: string }>("POST", endpoint, body, signal);
      } catch (error) {
        // 如果被动回复 msg_id 已过期且非用户强制指定，降级为主动消息重试一次
        if (replyMeta.msgId && !options.replyToMessageId) {
          const activeBody = { ...body };
          delete activeBody.msg_id;
          delete activeBody.msg_seq;
          sent = await this.apiRequest<{ id?: string }>("POST", endpoint, activeBody, signal);
        } else {
          throw error;
        }
      }
      if (sent.id) messageIds.push(String(sent.id));
      recordOutboundSignature(chatKey, cleanText);
      if (!options.intermediate) {
        this.recordSelfOutboundMessage(chatType, targetId, cleanText, sent.id ? String(sent.id) : undefined);
        replyTurnStorage.getStore()?.sentChatKeys.add(chatKey);
      }
    }

    this.lastOutboundAtByChat.set(chatKey, Date.now());
    return {
      ok: true,
      chatKey,
      chatType,
      targetId,
      messageId: messageIds.at(-1) ?? null,
      messageIds,
      redactedSecretsCount: redactedCount,
    };
  }

  async downloadImageToWorkspace(
    options: { imageUrl: string; savePath?: string; chatType?: OfficialChatType },
    files: ToolFiles,
    signal?: AbortSignal,
  ) {
    const { bytes, contentType, ext: safeExt } = await this.fetchAttachmentBytes(options.imageUrl, signal);
    const hash = createHash("sha256").update(bytes).digest("hex").slice(0, 16);
    let defaultFolder = "tmp";
    if (!options.savePath?.trim() && (!options.chatType || normalizeChatType(options.chatType) === "group")) {
      const classifier = getGlobalImageClassifierHandler();
      if (classifier) {
        const category = await classifier({
          bytes,
          contentType,
          hint: { chatType: "group" },
          signal,
        }).catch(() => "tmp" as const);
        if (category === "sticker") defaultFolder = "表情包";
      }
    }
    const defaultName = `${defaultFolder}/qq-${hash}${safeExt}`;
    const targetPath = (options.savePath?.trim() || defaultName).replaceAll("\\", "/");
    const dir = posix.dirname(targetPath);
    if (dir && dir !== ".") {
      await files.mkdir(dir, true);
    }
    await files.writeFile(targetPath, bytes);
    return {
      savedPath: targetPath,
      category: options.savePath?.trim() ? "custom" : defaultFolder === "表情包" ? "sticker" : "tmp",
      byteLength: bytes.byteLength,
    };
  }
}

let sharedOfficialManager: OfficialBotConnectionManager | null = null;

export function getOfficialBotManager(config: QqOfficialConfig): OfficialBotConnectionManager {
  if (!sharedOfficialManager) {
    sharedOfficialManager = new OfficialBotConnectionManager(config);
  } else {
    sharedOfficialManager.updateConfig(config);
  }
  return sharedOfficialManager;
}
