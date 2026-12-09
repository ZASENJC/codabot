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
} & QqReplyPolicy;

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
