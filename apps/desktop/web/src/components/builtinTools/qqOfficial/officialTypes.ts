export type OfficialAuthMode = "qr" | "credentials";

export type OfficialChatType = "group" | "c2c" | "private" | "channel" | "dms";

export type NormalizedOfficialChatType = "group" | "c2c" | "channel" | "dms";

export type QqOfficialConfig = {
  authMode: OfficialAuthMode;
  appId: string;
  appSecret: string;
  sandbox: boolean;
  ownerOpenid: string;
  // 接收 QQ 消息的 Coda（专属文件夹名 cd-<uuid>），空为主 Coda；所有 Coda 都能主动用 QQ 发消息。
  inboundCoda: string;
  modelId: string;
  redactSecrets: boolean;
  readOnly: boolean;
  stickerReplyRules: StickerReplyRule[];
  // QQ 会话记忆（docs/imConnectorDesign.md §7）：白名单与开关只能在设置面板里改。
  chatMemory: ChatMemoryConfig;
} & QqReplyPolicy;

export type ChatMemoryType = "group" | "c2c";

export type ChatMemoryEntry = { chatType: ChatMemoryType; targetId: string; note: string };

export type ChatMemoryFeatures = {
  tool: boolean;
  extraction: boolean;
  rules: boolean;
  ephemeral: boolean;
  vector: boolean;
  consolidation: boolean;
  skills: boolean;
  pinned: boolean;
  crossQuery: boolean;
};

export type ChatMemoryConfig = { whitelist: ChatMemoryEntry[]; features: ChatMemoryFeatures };

export type ChatMemoryRow = {
  dir: string | null;
  chatType: ChatMemoryType;
  targetId: string;
  name: string;
  whitelisted: boolean;
  count: number | null;
  updatedAt: string | null;
};

export type RecentChat = { chatType: ChatMemoryType; targetId: string; name: string; lastAt: number };

export const defaultChatMemoryFeatures: ChatMemoryFeatures = {
  tool: true,
  extraction: true,
  rules: true,
  ephemeral: true,
  vector: true,
  consolidation: true,
  skills: false,
  pinned: true,
  crossQuery: true,
};

/** 设置里存的 chatMemory 可能缺字段或来自旧版本：补齐缺省开关，丢掉无效的白名单项。 */
export function normalizeChatMemory(raw: unknown): ChatMemoryConfig {
  const value = raw && typeof raw === "object" ? raw as Record<string, unknown> : {};
  const features = value.features && typeof value.features === "object" ? value.features as Record<string, unknown> : {};
  const merged = { ...defaultChatMemoryFeatures };
  for (const key of Object.keys(merged) as (keyof ChatMemoryFeatures)[]) {
    if (typeof features[key] === "boolean") merged[key] = features[key] as boolean;
  }
  const whitelist = Array.isArray(value.whitelist)
    ? value.whitelist.flatMap((item): ChatMemoryEntry[] => {
      if (!item || typeof item !== "object") return [];
      const entry = item as Record<string, unknown>;
      const chatType: ChatMemoryType | undefined = entry.chatType === "group" || entry.chatType === "c2c" ? entry.chatType : undefined;
      const targetId = typeof entry.targetId === "string" ? entry.targetId.trim() : "";
      if (!chatType || !targetId) return [];
      return [{ chatType, targetId, note: typeof entry.note === "string" ? entry.note : "" }];
    })
    : [];
  return { whitelist, features: merged };
}

// 入站回复策略：被@回复概率（单聊与频道私信沿用）与主动回复概率均为 0–100 的整数百分比；白名单为允许主动回复的 group_openid 或 channel_id。
export type QqReplyPolicy = {
  autoReplyProbability: number;
  proactiveReplyProbability: number;
  proactiveGroupWhitelist: string[];
};

export type AutoReplyTrigger = "mention" | "proactive";

// 自动回表情规则：命中指定群里的指定发送者时，自动回一张表情图。
export type StickerReplyRule = {
  enabled: boolean;
  groupId: string;
  senderId: string;
  imagePath: string;
  cooldownSeconds: number;
};

export interface StoredOfficialCredentials {
  appId: string;
  appSecret: string;
  ownerOpenid?: string;
  updatedAt: number;
}

export interface QqOfficialConnectionStatus {
  authMode: OfficialAuthMode;
  phase: "idle" | "waitingScan" | "connecting" | "ready" | "expired" | "error";
  connected: boolean;
  qrDataUrl?: string;
  authUrl?: string;
  message?: string;
  lastError?: string | null;
  account?: { id: string; nickname: string };
  boundCredentials?: {
    appId: string;
    hasSecret: boolean;
    ownerOpenid?: string;
  };
}

export interface OfficialAttachmentItem {
  contentType: string;
  filename: string;
  url: string;
  width?: number;
  height?: number;
  size?: number;
  savedPath?: string;
  category?: "sticker" | "tmp";
}

export interface OfficialMessageItem {
  messageId: string;
  chatKey: string;
  chatType: NormalizedOfficialChatType;
  targetId: string;
  guildId?: string;
  channelId?: string;
  senderId: string;
  senderName: string;
  isOwner: boolean;
  isSelf: boolean;
  mentionedBot: boolean;
  timestamp: number;
  timeText: string;
  text: string;
  attachments: OfficialAttachmentItem[];
  eventType: string;
}

export interface OfficialChatSummary {
  chatKey: string;
  chatType: NormalizedOfficialChatType;
  targetId: string;
  guildId?: string;
  unreadCount: number;
  totalBuffered: number;
  lastMessageAt: number;
  lastSenderName: string;
  lastPreview: string;
}
