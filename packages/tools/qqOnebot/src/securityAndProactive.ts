import type { AutoReplyTrigger, NormalizedForwardNode, OnebotSegment, ParsedImageAttachment, QqReplyPolicy } from "./onebotTypes";

// 群聊被 @ 时（私聊沿用）按被@回复概率抽样；未 @ 的群消息只有群号在白名单内才按主动回复概率抽样。
export function decideAutoReply(policy: QqReplyPolicy, message: { chatType: "private" | "group"; targetId: string; mentionedBot: boolean }): AutoReplyTrigger | undefined {
  if (message.chatType === "private" || message.mentionedBot) {
    return Math.random() * 100 < policy.autoReplyProbability ? "mention" : undefined;
  }
  if (!policy.proactiveGroupWhitelist.includes(message.targetId)) return undefined;
  return Math.random() * 100 < policy.proactiveReplyProbability ? "proactive" : undefined;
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

interface OutboundSignatureEntry {
  signature: string;
  sentAt: number;
}

const recentSignaturesByChat = new Map<string, OutboundSignatureEntry[]>();
const duplicateWindowMs = 45_000;
const maxTrackedSignatures = 12;

export function normalizeSignatureText(text: string): string {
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
  const list = (recentSignaturesByChat.get(chatKey) ?? []).filter(entry => now - entry.sentAt <= duplicateWindowMs);
  list.push({ signature: normalized, sentAt: now });
  while (list.length > maxTrackedSignatures) list.shift();
  recentSignaturesByChat.set(chatKey, list);
}

export function unescapeCqValue(raw: string): string {
  return raw
    .replaceAll("&#91;", "[")
    .replaceAll("&#93;", "]")
    .replaceAll("&#44;", ",")
    .replaceAll("&amp;", "&");
}

export function parseCqCodeToSegments(raw: string): OnebotSegment[] {
  const segments: OnebotSegment[] = [];
  const pattern = /\[CQ:([a-zA-Z0-9_.-]+)(?:,([^\]]*))?\]/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(raw)) !== null) {
    if (match.index > lastIndex) {
      segments.push({ type: "text", data: { text: unescapeCqValue(raw.slice(lastIndex, match.index)) } });
    }
    const type = match[1]!;
    const paramText = match[2] ?? "";
    const data: Record<string, string> = {};
    if (paramText) {
      for (const pair of paramText.split(",")) {
        const eqIndex = pair.indexOf("=");
        if (eqIndex <= 0) continue;
        const key = pair.slice(0, eqIndex).trim();
        const value = unescapeCqValue(pair.slice(eqIndex + 1));
        data[key] = value;
      }
    }
    segments.push({ type, data });
    lastIndex = pattern.lastIndex;
  }
  if (lastIndex < raw.length) {
    segments.push({ type: "text", data: { text: unescapeCqValue(raw.slice(lastIndex)) } });
  }
  return segments;
}

export interface RenderedMessageContent {
  text: string;
  replyToId?: string;
  forwardIds: string[];
  images: ParsedImageAttachment[];
  voiceFiles: string[];
  mentionedIds: string[];
  mentionedAll: boolean;
}

export function renderOnebotContent(content: unknown): RenderedMessageContent {
  const segments: OnebotSegment[] = Array.isArray(content)
    ? (content as OnebotSegment[])
    : typeof content === "string"
      ? parseCqCodeToSegments(content)
      : [];

  const parts: string[] = [];
  let replyToId: string | undefined;
  const forwardIds: string[] = [];
  const images: ParsedImageAttachment[] = [];
  const voiceFiles: string[] = [];
  const mentionedIds: string[] = [];
  let mentionedAll = false;

  for (const segment of segments) {
    if (!segment || typeof segment !== "object") continue;
    const type = String(segment.type ?? "");
    const data = (segment.data && typeof segment.data === "object" ? segment.data : {}) as Record<string, unknown>;

    if (type === "text") {
      const text = String(data.text ?? "");
      if (text) parts.push(text);
    } else if (type === "at") {
      const qq = String(data.qq ?? data.user_id ?? "").trim();
      const name = String(data.name ?? "").trim();
      if (qq === "all") {
        mentionedAll = true;
        parts.push("@全体成员");
      } else if (qq) {
        mentionedIds.push(qq);
        parts.push(name ? `@${name}(${qq})` : `@${qq}`);
      }
    } else if (type === "reply") {
      const id = String(data.id ?? data.message_id ?? "").trim();
      if (id) {
        replyToId = id;
        parts.push(`[回复:${id}]`);
      }
    } else if (type === "image" || type === "mface") {
      const file = String(data.file ?? data.filename ?? data.url ?? "").trim();
      const url = String(data.url ?? (file.startsWith("http") ? file : "")).trim();
      const summary = String(data.summary ?? "").trim();
      const emojiId = String(data.emoji_id ?? data.emoji_package_id ?? "").trim();
      const rawSubType = data.sub_type ?? data.subType;
      const parsedSubType = rawSubType !== undefined && rawSubType !== "" && Number.isFinite(Number(rawSubType))
        ? Number(rawSubType)
        : undefined;
      const isMface = type === "mface" || Boolean(emojiId);
      if (file || url) {
        images.push({
          file: file || url,
          url,
          ...(summary ? { summary } : {}),
          ...(isMface ? { isMface: true } : {}),
          ...(emojiId ? { emojiId } : {}),
          ...(parsedSubType !== undefined ? { subType: parsedSubType } : {}),
        });
      }
      parts.push(`[图片${summary ? `:${summary}` : ""}${file ? ` file=${file}` : ""}]`);
    } else if (type === "record") {
      const file = String(data.file ?? data.url ?? "").trim();
      const text = String(data.text ?? "").trim();
      if (file) voiceFiles.push(file);
      parts.push(text ? `[语音:${text}]` : `[语音${file ? ` file=${file}` : ""}]`);
    } else if (type === "forward") {
      const id = String(data.id ?? "").trim();
      if (id) {
        forwardIds.push(id);
        parts.push(`[合并转发:${id}]`);
      } else {
        parts.push("[合并转发]");
      }
    } else if (type === "face") {
      const id = String(data.id ?? "").trim();
      parts.push(`[QQ表情:${id || "未知"}]`);
    } else if (type === "json" || type === "xml") {
      const rawData = String(data.data ?? "");
      let title = "";
      if (type === "json" && rawData) {
        try {
          const parsed = JSON.parse(rawData) as Record<string, unknown>;
          const meta = parsed.meta && typeof parsed.meta === "object" ? (parsed.meta as Record<string, unknown>) : undefined;
          const firstMeta = meta ? (Object.values(meta)[0] as Record<string, unknown> | undefined) : undefined;
          title = String(parsed.prompt ?? firstMeta?.title ?? firstMeta?.desc ?? "").trim();
        } catch {
          title = rawData.slice(0, 80);
        }
      }
      parts.push(title ? `[卡片:${title}]` : `[${type.toUpperCase()}卡片]`);
    } else if (type === "video") {
      const file = String(data.file ?? data.url ?? "").trim();
      parts.push(`[视频${file ? ` file=${file}` : ""}]`);
    } else if (type === "file") {
      const name = String(data.file ?? data.name ?? "").trim();
      parts.push(`[文件${name ? `:${name}` : ""}]`);
    } else if (type === "poke") {
      parts.push("[戳一戳]");
    } else if (type) {
      parts.push(`[${type}]`);
    }
  }

  return {
    text: parts.join("").trim(),
    replyToId,
    forwardIds,
    images,
    voiceFiles,
    mentionedIds,
    mentionedAll,
  };
}

export function normalizeForwardNodes(payload: unknown): NormalizedForwardNode[] {
  const data = (payload && typeof payload === "object" ? payload : {}) as Record<string, unknown>;
  const rawList = Array.isArray(data.messages)
    ? data.messages
    : Array.isArray(data.message)
      ? data.message
      : Array.isArray(payload)
        ? payload
        : [];

  return rawList.map(entry => {
    const node = (entry && typeof entry === "object" ? entry : {}) as Record<string, unknown>;
    const inner = (node.data && typeof node.data === "object" ? node.data : node) as Record<string, unknown>;
    const sender = (inner.sender && typeof inner.sender === "object" ? inner.sender : {}) as Record<string, unknown>;
    const senderName = String(
      sender.card || sender.nickname || inner.nickname || inner.name || sender.user_id || inner.user_id || "群成员",
    ).trim();
    const senderId = String(sender.user_id ?? inner.user_id ?? inner.uin ?? "").trim();
    const timeValue = Number(inner.time ?? node.time ?? 0);
    const content = inner.content ?? inner.message ?? inner.raw_message ?? "";
    return {
      senderName,
      senderId,
      ...(Number.isFinite(timeValue) && timeValue > 0 ? { timestamp: timeValue } : {}),
      content,
    };
  });
}

interface ProactiveGroupState {
  lastAttemptAt: number;
  sentTimestamps: number[];
  skipStreak: number;
}

const proactiveStates = new Map<string, ProactiveGroupState>();
const skipBackoffBase = 0.55;
const maxSkipStreak = 6;

export function skipBackoffFactor(skipStreak: number): number {
  const clamped = Math.min(Math.max(0, Math.floor(skipStreak)), maxSkipStreak);
  return Math.pow(skipBackoffBase, clamped);
}

export function poissonHitProbability(ratePerHour: number, elapsedMs: number): number {
  if (ratePerHour <= 0 || elapsedMs <= 0) return 0;
  const lambdaPerMs = ratePerHour / 3_600_000;
  return 1 - Math.exp(-lambdaPerMs * elapsedMs);
}

export function isWithinQuietHours(now: Date, quietStartHour?: number, quietEndHour?: number): boolean {
  if (quietStartHour === undefined || quietEndHour === undefined || quietStartHour === quietEndHour) return false;
  const hour = now.getHours();
  if (quietStartHour < quietEndHour) return hour >= quietStartHour && hour < quietEndHour;
  return hour >= quietStartHour || hour < quietEndHour;
}

export interface ProactiveCheckInput {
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
}

export function evaluateProactiveChat(input: ProactiveCheckInput, now = Date.now()) {
  const ratePerHour = input.ratePerHour ?? 1.2;
  const minMessages = input.minMessages ?? 3;
  const cooldownMinutes = input.cooldownMinutes ?? 20;
  const maxPerHour = input.maxPerHour ?? 2;

  const state = proactiveStates.get(input.chatKey) ?? {
    lastAttemptAt: now - 15 * 60_000,
    sentTimestamps: [],
    skipStreak: 0,
  };
  state.sentTimestamps = state.sentTimestamps.filter(ts => now - ts < 3_600_000);

  if (input.recordOutcome === "sent") {
    state.lastAttemptAt = now;
    state.sentTimestamps.push(now);
    state.skipStreak = 0;
    proactiveStates.set(input.chatKey, state);
    return {
      shouldSpeak: true,
      reason: "已记录本次主动发言并重置连跳计数",
      skipStreak: state.skipStreak,
      sentInLastHour: state.sentTimestamps.length,
    };
  }

  if (input.recordOutcome === "skipped") {
    state.lastAttemptAt = now;
    state.skipStreak = Math.min(state.skipStreak + 1, maxSkipStreak);
    proactiveStates.set(input.chatKey, state);
    return {
      shouldSpeak: false,
      reason: `已记录跳过，当前连跳次数 ${state.skipStreak}（后续概率衰减系数 ${skipBackoffFactor(state.skipStreak).toFixed(2)}）`,
      skipStreak: state.skipStreak,
      sentInLastHour: state.sentTimestamps.length,
    };
  }

  if (isWithinQuietHours(new Date(now), input.quietStartHour, input.quietEndHour)) {
    return {
      shouldSpeak: false,
      reason: "当前处于免打扰时段",
      probability: 0,
      skipStreak: state.skipStreak,
      sentInLastHour: state.sentTimestamps.length,
    };
  }

  if (state.sentTimestamps.length >= maxPerHour) {
    return {
      shouldSpeak: false,
      reason: `过去 1 小时内已主动发言 ${state.sentTimestamps.length} 次，达到上限 ${maxPerHour} 次`,
      probability: 0,
      skipStreak: state.skipStreak,
      sentInLastHour: state.sentTimestamps.length,
    };
  }

  const lastSentAt = state.sentTimestamps[state.sentTimestamps.length - 1] ?? 0;
  const cooldownMs = cooldownMinutes * 60_000;
  if (lastSentAt > 0 && now - lastSentAt < cooldownMs) {
    const remainingMinutes = Math.ceil((cooldownMs - (now - lastSentAt)) / 60_000);
    return {
      shouldSpeak: false,
      reason: `距离上次主动发言未满冷却时间，还需等待约 ${remainingMinutes} 分钟`,
      probability: 0,
      skipStreak: state.skipStreak,
      sentInLastHour: state.sentTimestamps.length,
    };
  }

  if (input.recentMessageCount < minMessages && input.unreadCount < minMessages) {
    return {
      shouldSpeak: false,
      reason: `近期群聊消息数（${Math.max(input.recentMessageCount, input.unreadCount)}）低于活跃门槛（${minMessages}）`,
      probability: 0,
      skipStreak: state.skipStreak,
      sentInLastHour: state.sentTimestamps.length,
    };
  }

  const elapsedMs = Math.max(60_000, now - state.lastAttemptAt);
  const effectiveRate = ratePerHour * skipBackoffFactor(state.skipStreak);
  const probability = poissonHitProbability(effectiveRate, elapsedMs);
  const roll = Math.random();
  const hit = roll < probability;

  state.lastAttemptAt = now;
  proactiveStates.set(input.chatKey, state);

  return {
    shouldSpeak: hit,
    reason: hit
      ? `泊松抽样命中（roll=${roll.toFixed(3)} < P=${probability.toFixed(3)}，有效频率=${effectiveRate.toFixed(2)}/h）`
      : `泊松抽样未命中（roll=${roll.toFixed(3)} >= P=${probability.toFixed(3)}，有效频率=${effectiveRate.toFixed(2)}/h），建议继续潜水`,
    probability: Number(probability.toFixed(4)),
    roll: Number(roll.toFixed(4)),
    effectiveRatePerHour: Number(effectiveRate.toFixed(3)),
    skipStreak: state.skipStreak,
    sentInLastHour: state.sentTimestamps.length,
  };
}
