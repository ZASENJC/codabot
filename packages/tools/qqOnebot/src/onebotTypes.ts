export type ConnectionMode = "forward" | "reverse";

export type ConnectionSource = "websocket" | "qr";

export interface QqConnectionStatus {
  source: ConnectionSource;
  phase: "idle" | "preparing" | "starting" | "waitingScan" | "waitingConfirm" | "connecting" | "ready" | "expired" | "error";
  connected: boolean;
  qrDataUrl?: string;
  message?: string;
  account?: { id: string; nickname: string };
}

export type QqOnebotConfig = {
  connectionSource: ConnectionSource;
  mode: ConnectionMode;
  wsUrl: string;
  accessToken: string;
  ownerQq: string;
  modelId: string;
  longMessageThreshold: number;
  redactSecrets: boolean;
  readOnly: boolean;
} & QqReplyPolicy;

// 入站回复策略：被@回复概率（私聊沿用）与主动回复概率均为 0–100 的整数百分比；白名单为允许主动回复的群号。
export type QqReplyPolicy = {
  autoReplyProbability: number;
  proactiveReplyProbability: number;
  proactiveGroupWhitelist: string[];
};

export type AutoReplyTrigger = "mention" | "proactive";

export interface OnebotSegment {
  type: string;
  data?: Record<string, unknown>;
}

export interface OnebotRawEvent {
  time?: number;
  self_id?: number | string;
  post_type?: string;
  message_type?: string;
  sub_type?: string;
  notice_type?: string;
  message_id?: number | string;
  user_id?: number | string;
  group_id?: number | string;
  group_name?: string;
  target_id?: number | string;
  operator_id?: number | string;
  raw_message?: string;
  message?: string | OnebotSegment[];
  sender?: {
    user_id?: number | string;
    nickname?: string;
    card?: string;
    role?: string;
  };
  echo?: string;
  status?: string;
  retcode?: number;
  data?: unknown;
  msg?: string;
  wording?: string;
}

export interface ParsedImageAttachment {
  file: string;
  url: string;
  summary?: string;
  isMface?: boolean;
  emojiId?: string;
  subType?: number;
  savedPath?: string;
  category?: "sticker" | "tmp";
}

export interface ParsedMessageItem {
  messageId: string;
  chatKey: string;
  chatType: "private" | "group";
  targetId: string;
  groupName?: string;
  senderId: string;
  senderName: string;
  senderRole?: string;
  isOwner: boolean;
  isSelf: boolean;
  mentionedBot: boolean;
  timestamp: number;
  timeText: string;
  text: string;
  replyToId?: string;
  forwardIds: string[];
  expandedForwards?: Record<string, string>;
  images: ParsedImageAttachment[];
  voiceFiles: string[];
  rawKind: "message" | "poke";
}

export interface ChatBufferSummary {
  chatKey: string;
  chatType: "private" | "group";
  targetId: string;
  unreadCount: number;
  totalBuffered: number;
  lastMessageAt: number;
  lastSenderName: string;
  lastPreview: string;
}

export interface NormalizedForwardNode {
  senderName: string;
  senderId: string;
  timestamp?: number;
  content: unknown;
}
