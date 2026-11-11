import { createHash, timingSafeEqual } from "node:crypto";
import { extname, posix } from "node:path";
import type { ToolFiles } from "@coda/tools-scaffold/runtime";
import type {
  ChatBufferSummary,
  OnebotRawEvent,
  OnebotSegment,
  AutoReplyTrigger,
  ParsedMessageItem,
  QqOnebotConfig,
  QqReplyPolicy,
} from "./onebotTypes";
import {
  checkDuplicateOutbound,
  decideAutoReply,
  normalizeForwardNodes,
  recordOutboundSignature,
  redactSensitiveText,
  renderOnebotContent,
} from "./securityAndProactive";

class OnebotProtocolError extends Error {
  constructor(message: string, readonly retcode: number | undefined) {
    super(message);
  }
}

interface PendingRequest {
  resolve: (value: unknown) => void;
  reject: (reason: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

interface ChatRingBuffer {
  chatKey: string;
  chatType: "private" | "group";
  targetId: string;
  items: ParsedMessageItem[];
  unreadIds: Set<string>;
}

interface ActiveSocket {
  send: (data: string) => void;
  close: () => void;
}

type OnebotInboundHandler = (event: {
  item: ParsedMessageItem;
  trigger: AutoReplyTrigger;
  sendReply: (text: string) => Promise<void>;
}) => void | Promise<void>;

type GroupImageIngestHandler = (input: {
  pluginName: "qqOfficial" | "qqOnebot";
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
    emojiId?: string;
    subType?: number;
    summary?: string;
    filename?: string;
    width?: number;
    height?: number;
  };
  signal?: AbortSignal;
}) => Promise<"sticker" | "tmp">;

type RecordGroupMessageHandler = (input: {
  pluginName: "qqOfficial" | "qqOnebot";
  groupId: string;
  groupName?: string;
  senderName: string;
  timeText: string;
  text: string;
}) => void | Promise<void>;

function getOnebotInboundHandler(): OnebotInboundHandler | undefined {
  const fn = (globalThis as Record<string, unknown>).__codaQqOnebotInboundHandler;
  return typeof fn === "function" ? (fn as OnebotInboundHandler) : undefined;
}

function getGlobalGroupImageIngestHandler(): GroupImageIngestHandler | undefined {
  const fn = (globalThis as Record<string, unknown>).__codaQqIngestGroupImage;
  return typeof fn === "function" ? (fn as GroupImageIngestHandler) : undefined;
}

function getGlobalImageClassifierHandler(): ImageClassifierHandler | undefined {
  const fn = (globalThis as Record<string, unknown>).__codaQqClassifyImage;
  return typeof fn === "function" ? (fn as ImageClassifierHandler) : undefined;
}

function getGlobalRecordGroupMessageHandler(): RecordGroupMessageHandler | undefined {
  const fn = (globalThis as Record<string, unknown>).__codaQqRecordGroupMessage;
  return typeof fn === "function" ? (fn as RecordGroupMessageHandler) : undefined;
}

const emptyOnebotFiles: ToolFiles = {
  readFile: async () => Buffer.alloc(0),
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

const maxBufferedPerChat = 200;
const maxForwardDepth = 3;
const maxForwardNodesPerExpand = 30;

function formatTimestamp(epochSeconds: number): string {
  const date = new Date(epochSeconds * 1000);
  const pad = (num: number) => String(num).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

// 反向监听没设 Access Token 时，任何能连上这个端口的程序都能冒充 QQ 消息（包括冒充主人），所以不启动监听。
export const reverseTokenRequired = "反向监听必须设置 Access Token（与 OneBot 客户端里填的一致），否则任何能连上这个端口的程序都能冒充 QQ 消息";

// 先各自取摘要再比较，耗时与 Token 内容无关。
function sameToken(given: string, expected: string): boolean {
  return timingSafeEqual(createHash("sha256").update(given).digest(), createHash("sha256").update(expected).digest());
}

export function diagnoseOutage(error: unknown, config: QqOnebotConfig): string {
  void config;
  const message = error instanceof Error ? error.message : String(error ?? "未知错误");
  if (message === reverseTokenRequired) return message;
  if (/ECONNREFUSED|Failed to connect|Connection refused/i.test(message)) {
    return "无法连接到 OneBot 服务端，请检查连接设置和客户端状态。";
  }
  if (/401|403|Unauthorized|Forbidden/i.test(message)) {
    return "OneBot WebSocket 鉴权失败（401/403），请检查插件配置中的 Access Token 是否与客户端一致。";
  }
  if (/timeout|超时/i.test(message)) {
    return "OneBot 响应超时：可能客户端进程存活但 QQ 账号已掉线或被风控冻结，请检查客户端登录状态。";
  }
  return "OneBot 通信异常，请检查连接设置和客户端状态。";
}

function buildForwardWsUrl(rawUrl: string, token: string): string {
  const trimmed = rawUrl.trim();
  if (!token.trim()) return trimmed;
  try {
    const parsed = new URL(trimmed);
    if (!parsed.searchParams.has("access_token")) {
      parsed.searchParams.set("access_token", token.trim());
    }
    return parsed.toString();
  } catch {
    return trimmed;
  }
}

export class OnebotConnectionManager {
  private config: QqOnebotConfig;
  private connectionKey = "";
  private activeSocket: ActiveSocket | null = null;
  private connectingSocket: ActiveSocket | null = null;
  private generation = 0;
  private reverseServer: ReturnType<typeof Bun.serve<undefined>> | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private heartbeatTimer: ReturnType<typeof setInterval> | null = null;
  private reconnectAttempt = 0;
  private live = false;
  private lastPongAt = 0;
  private lastError = "";
  private echoSeq = 0;
  private selfId = "";
  private selfNickname = "QQ助手";
  private pending = new Map<string, PendingRequest>();
  private chatBuffers = new Map<string, ChatRingBuffer>();
  private forwardCache = new Map<string, string>();
  private replyQueues = new Map<string, Promise<void>>();

  constructor(config: QqOnebotConfig) {
    this.config = config;
    this.connectionKey = this.computeConnectionKey(config);
  }

  private computeConnectionKey(config: QqOnebotConfig): string {
    return `${config.mode}|${config.wsUrl.trim()}|${config.accessToken.trim()}`;
  }

  updateConfig(nextConfig: QqOnebotConfig): void {
    const nextKey = this.computeConnectionKey(nextConfig);
    this.config = nextConfig;
    if (nextKey !== this.connectionKey) {
      this.connectionKey = nextKey;
      this.stopConnection();
      this.ensureStarted();
    }
  }

  // 只替换回复策略，不动连接参数（扫码模式下连接地址来自托管运行包，不能用插件配置覆盖）。
  updateReplyPolicy(policy: QqReplyPolicy): void {
    this.config = { ...this.config, ...policy };
  }

  // 只替换运行期非连接配置，不动扫码或 WebSocket 连接参数。
  updateRuntimeConfig(nextConfig: QqOnebotConfig): void {
    this.config = {
      ...this.config,
      ownerQq: nextConfig.ownerQq,
      modelId: nextConfig.modelId,
      longMessageThreshold: nextConfig.longMessageThreshold,
      redactSecrets: nextConfig.redactSecrets,
      readOnly: nextConfig.readOnly,
      autoReplyProbability: nextConfig.autoReplyProbability,
      proactiveReplyProbability: nextConfig.proactiveReplyProbability,
      proactiveGroupWhitelist: nextConfig.proactiveGroupWhitelist,
    };
  }

  ensureStarted(): void {
    if (this.config.mode === "reverse") {
      if (!this.reverseServer) this.startReverseServer();
      return;
    }
    if (!this.activeSocket && !this.connectingSocket && !this.reconnectTimer) {
      this.connectForward();
    }
  }

  stopConnection(): void {
    this.generation += 1;
    this.reconnectAttempt = 0;
    if (this.connectingSocket) {
      try {
        this.connectingSocket.close();
      } catch {}
      this.connectingSocket = null;
    }
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.stopHeartbeat();
    if (this.activeSocket) {
      try {
        this.activeSocket.close();
      } catch {}
      this.activeSocket = null;
    }
    if (this.reverseServer) {
      try {
        this.reverseServer.stop(true);
      } catch {}
      this.reverseServer = null;
    }
    this.live = false;
    this.selfId = "";
    this.selfNickname = "QQ助手";
    this.rejectAllPending(new Error("OneBot 连接已重置"));
  }

  private rejectAllPending(error: Error): void {
    for (const [echo, item] of this.pending.entries()) {
      clearTimeout(item.timer);
      item.reject(error);
      this.pending.delete(echo);
    }
  }

  private noteAlive(): void {
    this.lastPongAt = Date.now();
    this.live = true;
    this.lastError = "";
  }

  private startHeartbeat(): void {
    this.stopHeartbeat();
    this.lastPongAt = Date.now();
    this.heartbeatTimer = setInterval(() => {
      if (!this.activeSocket) return;
      if (Date.now() - this.lastPongAt > 70_000) {
        this.lastError = "OneBot 心跳超时，正在重连";
        try {
          this.activeSocket.close();
        } catch {}
        return;
      }
      this.call("get_status", {}, 10_000).then(() => {
        this.noteAlive();
      }).catch(() => {});
    }, 30_000);
  }

  private stopHeartbeat(): void {
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
  }

  private scheduleReconnect(): void {
    if (this.config.mode !== "forward" || this.reconnectTimer) return;
    const delayMs = Math.min(1000 * Math.pow(2, this.reconnectAttempt), 30_000);
    this.reconnectAttempt += 1;
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      this.connectForward();
    }, delayMs);
  }

  private connectForward(): void {
    const targetUrl = buildForwardWsUrl(this.config.wsUrl, this.config.accessToken);
    const generation = this.generation;
    try {
      const headers: Record<string, string> = {};
      if (this.config.accessToken.trim()) {
        headers.Authorization = `Bearer ${this.config.accessToken.trim()}`;
      }
      const ws = new WebSocket(targetUrl, { headers } as unknown as string);
      const wrapped: ActiveSocket = {
        send: data => ws.send(data),
        close: () => ws.close(),
      };
      this.connectingSocket = wrapped;
      ws.addEventListener("open", () => {
        if (generation !== this.generation || this.connectingSocket !== wrapped) {
          try { ws.close(); } catch {}
          return;
        }
        this.connectingSocket = null;
        this.activeSocket = wrapped;
        this.selfId = "";
        this.selfNickname = "QQ助手";
        this.reconnectAttempt = 0;
        this.lastPongAt = Date.now();
        this.startHeartbeat();
        this.refreshLoginInfo().catch(() => {});
      });
      ws.addEventListener("message", event => {
        if (generation !== this.generation || this.activeSocket !== wrapped) return;
        this.noteAlive();
        const text = typeof event.data === "string"
          ? event.data
          : new TextDecoder().decode(event.data as ArrayBuffer);
        this.handleRawFrame(text);
      });
      ws.addEventListener("close", () => {
        if (generation !== this.generation) return;
        const connecting = this.connectingSocket === wrapped;
        if (connecting) this.connectingSocket = null;
        if (this.activeSocket === wrapped) {
          this.activeSocket = null;
          this.live = false;
          this.stopHeartbeat();
          this.rejectAllPending(new Error("OneBot WebSocket 连接已断开"));
        } else if (!connecting) return;
        this.scheduleReconnect();
      });
      ws.addEventListener("error", event => {
        if (generation !== this.generation) return;
        const message = (event as unknown as { message?: string }).message ?? "WebSocket 连接错误";
        this.lastError = message;
      });
    } catch (error) {
      this.lastError = error instanceof Error ? error.message : String(error);
      this.scheduleReconnect();
    }
  }

  private startReverseServer(): void {
    let port = 8082;
    let hostname = "127.0.0.1";
    try {
      const parsed = new URL(this.config.wsUrl);
      if (parsed.port) port = Number(parsed.port);
      if (parsed.hostname) hostname = parsed.hostname;
    } catch {}

    const expectedToken = this.config.accessToken.trim();
    if (!expectedToken) {
      this.lastError = reverseTokenRequired;
      return;
    }
    const generation = this.generation;
    let currentReverseSocket: object | null = null;
    try {
      this.reverseServer = Bun.serve<undefined>({
        port,
        hostname,
        fetch: (req, server) => {
          const authHeader = req.headers.get("authorization") ?? "";
          const urlToken = new URL(req.url).searchParams.get("access_token") ?? "";
          const bearerToken = authHeader.replace(/^Bearer\s+/i, "").trim();
          if (!sameToken(bearerToken, expectedToken) && !sameToken(urlToken, expectedToken)) {
            return new Response("Unauthorized", { status: 401 });
          }
          if (server.upgrade(req, { data: undefined })) return undefined;
          return new Response("OneBot v11 Reverse WebSocket Server", { status: 200 });
        },
        websocket: {
          open: ws => {
            if (generation !== this.generation) { ws.close(); return; }
            const previous = this.activeSocket;
            currentReverseSocket = ws;
            this.activeSocket = {
              send: data => ws.send(data),
              close: () => ws.close(),
            };
            if (previous) {
              this.rejectAllPending(new Error("反向 OneBot 客户端已替换"));
              try { previous.close(); } catch {}
            }
            this.selfId = "";
            this.selfNickname = "QQ助手";
            this.noteAlive();
            this.startHeartbeat();
            this.refreshLoginInfo().catch(() => {});
          },
          message: (ws, message) => {
            if (generation !== this.generation || currentReverseSocket !== ws) return;
            this.noteAlive();
            const text = typeof message === "string" ? message : new TextDecoder().decode(message);
            this.handleRawFrame(text);
          },
          close: ws => {
            if (generation !== this.generation || currentReverseSocket !== ws) return;
            currentReverseSocket = null;
            this.activeSocket = null;
            this.live = false;
            this.stopHeartbeat();
            this.rejectAllPending(new Error("反向 OneBot 客户端已断开"));
          },
        },
      });
      this.lastError = "";
    } catch (error) {
      this.lastError = error instanceof Error ? error.message : String(error);
    }
  }

  private async refreshLoginInfo(): Promise<void> {
    const info = (await this.call("get_login_info", {}, 10_000)) as { user_id?: number | string; nickname?: string } | null;
    if (info && typeof info === "object") {
      if (info.user_id !== undefined) this.selfId = String(info.user_id);
      if (info.nickname) this.selfNickname = String(info.nickname);
    }
  }

  private handleRawFrame(rawText: string): void {
    let payload: OnebotRawEvent;
    try {
      payload = JSON.parse(rawText) as OnebotRawEvent;
    } catch {
      return;
    }

    if (payload.self_id !== undefined && !this.selfId) {
      this.selfId = String(payload.self_id);
    }

    if (payload.echo && this.pending.has(payload.echo)) {
      const pending = this.pending.get(payload.echo)!;
      this.pending.delete(payload.echo);
      clearTimeout(pending.timer);
      const ok = payload.status === "ok" || payload.retcode === 0;
      if (ok) {
        pending.resolve(payload.data);
      } else {
        const reason = payload.wording || payload.msg || `OneBot 返回错误码 ${payload.retcode ?? "unknown"}`;
        pending.reject(new OnebotProtocolError(`OneBot 调用失败（retcode=${payload.retcode ?? "unknown"}）：${reason}`, payload.retcode));
      }
      return;
    }

    if (payload.post_type === "message" || payload.post_type === "message_sent") {
      this.ingestMessageEvent(payload);
    } else if (payload.post_type === "notice" && payload.notice_type === "notify" && payload.sub_type === "poke") {
      this.ingestPokeEvent(payload);
    }
  }

  private getOrCreateChatBuffer(chatType: "private" | "group", targetId: string): ChatRingBuffer {
    const chatKey = `${chatType}:${targetId}`;
    let buffer = this.chatBuffers.get(chatKey);
    if (!buffer) {
      buffer = { chatKey, chatType, targetId, items: [], unreadIds: new Set() };
      this.chatBuffers.set(chatKey, buffer);
    }
    return buffer;
  }

  private pushToBuffer(buffer: ChatRingBuffer, item: ParsedMessageItem): void {
    const existingIndex = buffer.items.findIndex(existing => existing.messageId === item.messageId);
    if (existingIndex >= 0) {
      buffer.items[existingIndex] = item;
      return;
    }
    buffer.items.push(item);
    if (!item.isSelf) {
      buffer.unreadIds.add(item.messageId);
    }
    while (buffer.items.length > maxBufferedPerChat) {
      const removed = buffer.items.shift();
      if (removed) buffer.unreadIds.delete(removed.messageId);
    }
  }

  private parseEventToMessageItem(payload: OnebotRawEvent): ParsedMessageItem | null {
    const isGroup = payload.message_type === "group" || payload.group_id !== undefined;
    const chatType: "private" | "group" = isGroup ? "group" : "private";
    const senderId = String(payload.user_id ?? payload.sender?.user_id ?? "").trim();
    const targetId = isGroup ? String(payload.group_id ?? "").trim() : senderId;
    if (!targetId) return null;

    const senderName = String(
      payload.sender?.card || payload.sender?.nickname || senderId || "未知用户",
    ).trim();
    const timestamp = Number(payload.time ?? Math.floor(Date.now() / 1000));
    const messageId = String(payload.message_id ?? `${timestamp}-${Math.random().toString(36).slice(2, 8)}`);
    const rendered = renderOnebotContent(payload.message ?? payload.raw_message ?? "");
    const ownerQq = this.config.ownerQq.trim();
    const isSelf = Boolean(this.selfId && senderId === this.selfId) || payload.post_type === "message_sent";
    const mentionedBot = Boolean(this.selfId && rendered.mentionedIds.includes(this.selfId));
    const groupName = isGroup && typeof payload.group_name === "string" && payload.group_name.trim()
      ? payload.group_name.trim()
      : undefined;

    return {
      messageId,
      chatKey: `${chatType}:${targetId}`,
      chatType,
      targetId,
      ...(groupName ? { groupName } : {}),
      senderId,
      senderName,
      ...(payload.sender?.role ? { senderRole: payload.sender.role } : {}),
      isOwner: Boolean(ownerQq && senderId === ownerQq),
      isSelf,
      mentionedBot,
      timestamp,
      timeText: formatTimestamp(timestamp),
      text: rendered.text || String(payload.raw_message ?? "").trim(),
      ...(rendered.replyToId ? { replyToId: rendered.replyToId } : {}),
      forwardIds: rendered.forwardIds,
      images: rendered.images,
      voiceFiles: rendered.voiceFiles,
      rawKind: "message",
    };
  }

  private ingestMessageEvent(payload: OnebotRawEvent): void {
    const parsed = this.parseEventToMessageItem(payload);
    if (!parsed) return;
    const buffer = this.getOrCreateChatBuffer(parsed.chatType, parsed.targetId);
    const alreadyExists = buffer.items.some(existing => existing.messageId === parsed.messageId);
    this.pushToBuffer(buffer, parsed);
    if (alreadyExists || parsed.isSelf) return;
    if (parsed.chatType === "group") {
      const recordGroup = getGlobalRecordGroupMessageHandler();
      if (recordGroup) {
        void Promise.resolve(
          recordGroup({
            pluginName: "qqOnebot",
            groupId: parsed.targetId,
            groupName: parsed.groupName,
            senderName: parsed.senderName,
            timeText: parsed.timeText,
            text: parsed.text,
          }),
        ).catch(() => {});
      }
    }
    const groupImageTask = parsed.chatType === "group" && parsed.images.length > 0
      ? this.silentlyIngestGroupImages(parsed)
      : undefined;
    if (this.config.readOnly) return;
    const trigger = decideAutoReply(this.config, parsed);
    if (trigger) this.enqueueOnebotAutoReply(parsed, trigger, groupImageTask);
  }

  private async silentlyIngestGroupImages(item: ParsedMessageItem): Promise<void> {
    const ingest = getGlobalGroupImageIngestHandler();
    if (!ingest) return;
    for (const img of item.images) {
      const ref = img.url || img.file;
      if (!ref) continue;
      try {
        const { bytes, contentType } = await this.fetchOnebotImageBytes(ref);
        const saved = await ingest({
          pluginName: "qqOnebot",
          bytes,
          rawNameOrUrl: img.file || img.url,
          contentType,
          hint: {
            chatType: item.chatType,
            isMface: img.isMface,
            ...(img.emojiId ? { emojiId: img.emojiId } : {}),
            subType: img.subType,
            summary: img.summary,
            filename: img.file,
          },
        });
        img.savedPath = saved.savedPath;
        if (saved.category === "sticker" || saved.category === "tmp") {
          img.category = saved.category;
        }
        if (img.file) {
          item.text = item.text.replace(
            `file=${img.file}]`,
            `file=${img.file} saved=${saved.savedPath}]`,
          );
        }
      } catch {}
    }
  }

  private enqueueOnebotAutoReply(item: ParsedMessageItem, trigger: AutoReplyTrigger, beforeReply?: Promise<void>): void {
    const handler = getOnebotInboundHandler();
    if (!handler) return;
    const queuedGeneration = this.generation;
    const prev = this.replyQueues.get(item.chatKey) ?? Promise.resolve();
    const next = prev
      .then(async () => {
        if (beforeReply) await beforeReply.catch(() => {});
        const activeHandler = getOnebotInboundHandler();
        if (!activeHandler || this.generation !== queuedGeneration || this.config.readOnly) return;
        await activeHandler({
          item,
          trigger,
          sendReply: async (replyText: string) => {
            const trimmed = replyText.trim();
            if (!trimmed || this.generation !== queuedGeneration || this.config.readOnly) return;
            await this.sendMessage(
              {
                chatType: item.chatType,
                targetId: item.targetId,
                text: trimmed,
                // 主动插话不引用原消息，像群友自然接话。
                ...(trigger === "mention" ? { replyToMessageId: item.messageId } : {}),
              },
              emptyOnebotFiles,
            );
          },
        });
      })
      .catch(error => {
        console.error("处理 QQ三方连接器入站消息回复失败：", error);
      });
    this.replyQueues.set(item.chatKey, next);
  }

  private ingestPokeEvent(payload: OnebotRawEvent): void {
    const isGroup = payload.group_id !== undefined;
    const chatType: "private" | "group" = isGroup ? "group" : "private";
    const senderId = String(payload.user_id ?? payload.operator_id ?? "").trim();
    const targetUserId = String(payload.target_id ?? "").trim();
    const targetId = isGroup ? String(payload.group_id ?? "").trim() : senderId;
    if (!targetId) return;

    const timestamp = Number(payload.time ?? Math.floor(Date.now() / 1000));
    const pokedSelf = Boolean(this.selfId && targetUserId === this.selfId);
    const ownerQq = this.config.ownerQq.trim();
    const item: ParsedMessageItem = {
      messageId: `poke-${timestamp}-${senderId}-${targetUserId}`,
      chatKey: `${chatType}:${targetId}`,
      chatType,
      targetId,
      senderId,
      senderName: senderId,
      isOwner: Boolean(ownerQq && senderId === ownerQq),
      isSelf: Boolean(this.selfId && senderId === this.selfId),
      mentionedBot: pokedSelf,
      timestamp,
      timeText: formatTimestamp(timestamp),
      text: pokedSelf ? `[拍一拍] 用户 ${senderId} 戳了戳你` : `[拍一拍] 用户 ${senderId} 戳了戳 ${targetUserId}`,
      forwardIds: [],
      images: [],
      voiceFiles: [],
      rawKind: "poke",
    };
    const buffer = this.getOrCreateChatBuffer(chatType, targetId);
    this.pushToBuffer(buffer, item);
  }

  async waitForConnection(maxWaitMs = 12_000, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    this.ensureStarted();
    if (this.config.mode === "reverse" && !this.config.accessToken.trim()) throw new Error(reverseTokenRequired);
    const deadline = Date.now() + maxWaitMs;
    while (!this.activeSocket && Date.now() < deadline) {
      signal?.throwIfAborted();
      await new Promise(resolve => setTimeout(resolve, 350));
    }
    signal?.throwIfAborted();
    if (!this.activeSocket) {
      throw new Error(diagnoseOutage(new Error(this.lastError || "ECONNREFUSED"), this.config));
    }
  }

  async call(action: string, params: Record<string, unknown> = {}, timeoutMs = 25_000, signal?: AbortSignal): Promise<unknown> {
    await this.waitForConnection(12_000, signal);
    signal?.throwIfAborted();
    const socket = this.activeSocket;
    if (!socket) {
      throw new Error(diagnoseOutage(new Error(this.lastError || "未建立连接"), this.config));
    }
    const echo = `coda-${Date.now()}-${++this.echoSeq}`;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(echo);
        reject(new Error(diagnoseOutage(new Error(`调用 ${action} 超时（${timeoutMs}ms）`), this.config)));
      }, timeoutMs);

      const onAbort = () => {
        clearTimeout(timer);
        this.pending.delete(echo);
        reject(new Error(`调用 ${action} 已取消`));
      };
      signal?.addEventListener("abort", onAbort, { once: true });

      this.pending.set(echo, {
        resolve: value => {
          signal?.removeEventListener("abort", onAbort);
          resolve(value);
        },
        reject: error => {
          signal?.removeEventListener("abort", onAbort);
          reject(error);
        },
        timer,
      });

      try {
        socket.send(JSON.stringify({ action, params, echo }));
      } catch (error) {
        clearTimeout(timer);
        this.pending.delete(echo);
        signal?.removeEventListener("abort", onAbort);
        reject(new Error(diagnoseOutage(error, this.config)));
      }
    });
  }

  getBufferSummaries(): ChatBufferSummary[] {
    const summaries: ChatBufferSummary[] = [];
    for (const buffer of this.chatBuffers.values()) {
      const lastItem = buffer.items[buffer.items.length - 1];
      if (!lastItem) continue;
      summaries.push({
        chatKey: buffer.chatKey,
        chatType: buffer.chatType,
        targetId: buffer.targetId,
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
    if (start) this.ensureStarted();
    let onlineStatus: unknown = null;
    if (this.activeSocket) {
      try {
        if (!this.selfId) await this.refreshLoginInfo();
        onlineStatus = await this.call("get_status", {}, 8_000, signal);
      } catch (error) {
        this.lastError = error instanceof Error ? error.message : String(error);
      }
    }
    const summaries = this.getBufferSummaries();
    const totalUnread = summaries.reduce((sum, item) => sum + item.unreadCount, 0);
    return {
      connected: Boolean(this.activeSocket),
      live: this.live,
      mode: this.config.mode,
      selfId: this.selfId || null,
      selfNickname: this.selfNickname,
      ownerQq: this.config.ownerQq || null,
      modelId: this.config.modelId.trim() || null,
      readOnly: this.config.readOnly,
      replyPolicy: {
        autoReplyProbability: this.config.autoReplyProbability,
        proactiveReplyProbability: this.config.proactiveReplyProbability,
        proactiveGroupWhitelist: this.config.proactiveGroupWhitelist,
      },
      lastError: this.lastError ? diagnoseOutage(this.lastError, this.config) : null,
      onlineStatus,
      totalUnread,
      activeChats: summaries.slice(0, 20),
    };
  }

  async listContacts(kind: "all" | "groups" | "friends" = "all", signal?: AbortSignal) {
    const groups = kind === "all" || kind === "groups"
      ? await this.call("get_group_list", {}, 15_000, signal) as Record<string, unknown>[]
      : [];
    const friends = kind === "all" || kind === "friends"
      ? await this.call("get_friend_list", {}, 15_000, signal) as Record<string, unknown>[]
      : [];
    if (!Array.isArray(groups) || !Array.isArray(friends)) throw new Error("QQ 联系人列表响应格式无效");
    return {
      groups: groups.map(item => ({
        groupId: String(item.group_id ?? ""),
        groupName: String(item.group_name ?? ""),
        memberCount: Number(item.member_count ?? 0),
        maxMemberCount: Number(item.max_member_count ?? 0),
      })),
      friends: (Array.isArray(friends) ? friends : []).map(item => ({
        userId: String(item.user_id ?? ""),
        nickname: String(item.nickname ?? ""),
        remark: String(item.remark ?? ""),
      })),
    };
  }

  async expandForwardTranscript(forwardId: string, depth = 1, signal?: AbortSignal): Promise<string> {
    const id = forwardId.trim();
    if (!id) return "[空合并转发]";
    if (this.forwardCache.has(id)) return this.forwardCache.get(id)!;

    const payload = await this.call("get_forward_msg", { id, message_id: id }, 20_000, signal);
    const nodes = normalizeForwardNodes(payload);
    if (!nodes.length) return `[合并转发:${id} 无内容]`;

    const lines: string[] = [];
    const indent = "  ".repeat(Math.max(0, depth - 1));
    for (const node of nodes.slice(0, maxForwardNodesPerExpand)) {
      const rendered = renderOnebotContent(node.content);
      let lineText = rendered.text || "[空消息]";
      if (depth < maxForwardDepth && rendered.forwardIds.length > 0) {
        const subParts: string[] = [];
        for (const nestedId of rendered.forwardIds.slice(0, 3)) {
          try {
            const subTranscript = await this.expandForwardTranscript(nestedId, depth + 1, signal);
            subParts.push(`\n${indent}  ┌─ [嵌套合并转发:${nestedId}]\n${subTranscript}\n${indent}  └─`);
          } catch {
            subParts.push(`[嵌套合并转发:${nestedId} 展开失败]`);
          }
        }
        lineText = `${lineText}${subParts.join("")}`;
      }
      const timeLabel = node.timestamp ? ` (${formatTimestamp(node.timestamp)})` : "";
      lines.push(`${indent}${node.senderName}${node.senderId ? `<${node.senderId}>` : ""}${timeLabel}: ${lineText}`);
    }
    if (nodes.length > maxForwardNodesPerExpand) {
      lines.push(`${indent}...（其余 ${nodes.length - maxForwardNodesPerExpand} 条记录已省略）`);
    }
    const transcript = lines.join("\n");
    this.forwardCache.set(id, transcript);
    return transcript;
  }

  async readMessages(
    options: {
      chatType?: "private" | "group";
      targetId?: string;
      limit?: number;
      unreadOnly?: boolean;
      fetchHistory?: boolean;
      expandForwards?: boolean;
      markRead?: boolean;
    },
    signal?: AbortSignal,
  ) {
    this.ensureStarted();
    const limit = Math.min(Math.max(1, options.limit ?? 25), 100);
    const expandForwards = options.expandForwards ?? true;
    const markRead = options.markRead ?? true;

    if (!options.targetId) {
      const summaries = this.getBufferSummaries();
      const recentUnread: ParsedMessageItem[] = [];
      for (const summary of summaries) {
        const buffer = this.chatBuffers.get(summary.chatKey);
        if (!buffer) continue;
        for (const item of buffer.items) {
          if (!options.unreadOnly || buffer.unreadIds.has(item.messageId)) {
            recentUnread.push(item);
          }
        }
      }
      recentUnread.sort((left, right) => left.timestamp - right.timestamp);
      const selected = recentUnread.slice(-limit);
      if (markRead) {
        for (const item of selected) {
          this.chatBuffers.get(item.chatKey)?.unreadIds.delete(item.messageId);
        }
      }
      return {
        chatSummaries: summaries,
        messages: selected,
      };
    }

    const chatType = options.chatType ?? "group";
    const targetId = options.targetId.trim();
    const buffer = this.getOrCreateChatBuffer(chatType, targetId);

    let historyCount: number | undefined;
    if (options.fetchHistory ?? buffer.items.length === 0) {
      const historyAction = chatType === "group" ? "get_group_msg_history" : "get_friend_msg_history";
      const historyParams = chatType === "group"
        ? { group_id: Number(targetId) || targetId, count: limit }
        : { user_id: Number(targetId) || targetId, count: limit };
      const rawHistory = (await this.call(historyAction, historyParams, 15_000, signal)) as { messages?: OnebotRawEvent[] } | OnebotRawEvent[];
      const list = Array.isArray(rawHistory) ? rawHistory : rawHistory?.messages;
      if (!Array.isArray(list)) throw new Error("QQ 历史消息响应格式无效");
      historyCount = list.length;
      for (const rawEvent of list) {
        const parsed = this.parseEventToMessageItem({
          ...rawEvent,
          message_type: chatType,
          ...(chatType === "group" ? { group_id: targetId } : { user_id: rawEvent.user_id ?? targetId }),
        });
        if (parsed) this.pushToBuffer(buffer, parsed);
      }
    }

    const sourceList = options.unreadOnly
      ? buffer.items.filter(item => buffer.unreadIds.has(item.messageId))
      : buffer.items;
    const selected = sourceList.slice(-limit);

    if (expandForwards) {
      let expandedCount = 0;
      for (const item of selected) {
        if (!item.forwardIds.length || expandedCount >= 5) continue;
        const expandedForwards: Record<string, string> = { ...(item.expandedForwards ?? {}) };
        for (const forwardId of item.forwardIds.slice(0, 2)) {
          if (expandedForwards[forwardId]) continue;
          try {
            expandedForwards[forwardId] = await this.expandForwardTranscript(forwardId, 1, signal);
            expandedCount += 1;
          } catch {}
        }
        item.expandedForwards = expandedForwards;
      }
    }

    if (markRead) {
      for (const item of selected) {
        buffer.unreadIds.delete(item.messageId);
      }
    }

    return {
      chatKey: buffer.chatKey,
      chatType,
      targetId,
      remainingUnreadCount: buffer.unreadIds.size,
      ...(historyCount === undefined ? {} : { historyCount }),
      messages: selected,
    };
  }

  async sendMessage(
    options: {
      chatType: "private" | "group";
      targetId: string;
      text?: string;
      replyToMessageId?: string;
      atUserIds?: string[];
      imageWorkspacePaths?: string[];
      recordWorkspacePath?: string;
      forceForward?: boolean;
    },
    files: ToolFiles,
    signal?: AbortSignal,
  ) {
    if (this.config.readOnly) {
      throw new Error("当前 QQ三方连接器处于只读潜水模式，禁止发送消息");
    }
    const targetId = options.targetId.trim();
    if (!targetId) throw new Error("请提供目标群号或 QQ 号 targetId");
    const chatKey = `${options.chatType}:${targetId}`;

    const rawText = String(options.text ?? "").trim();
    const { text: cleanText, redactedCount } = redactSensitiveText(rawText, this.config.redactSecrets);

    if (cleanText) {
      const duplicateCheck = checkDuplicateOutbound(chatKey, cleanText);
      if (duplicateCheck.duplicate) {
        throw new Error(`防复读拦截：相同内容已在 ${duplicateCheck.secondsAgo} 秒前发送到 ${chatKey}，请勿重复刷屏`);
      }
    }

    const segments: OnebotSegment[] = [];
    if (options.replyToMessageId) {
      segments.push({ type: "reply", data: { id: String(options.replyToMessageId) } });
    }
    if (options.chatType === "group" && options.atUserIds?.length) {
      for (const uid of options.atUserIds) {
        const trimmedUid = uid.trim();
        if (trimmedUid) segments.push({ type: "at", data: { qq: trimmedUid } });
      }
      if (cleanText) segments.push({ type: "text", data: { text: " " } });
    }
    if (cleanText) {
      segments.push({ type: "text", data: { text: cleanText } });
    }

    if (options.imageWorkspacePaths?.length) {
      for (const imagePath of options.imageWorkspacePaths) {
        const buffer = await files.readFile(imagePath);
        segments.push({
          type: "image",
          data: { file: `base64://${Buffer.from(buffer).toString("base64")}` },
        });
      }
    }

    if (options.recordWorkspacePath) {
      const buffer = await files.readFile(options.recordWorkspacePath);
      segments.push({
        type: "record",
        data: { file: `base64://${Buffer.from(buffer).toString("base64")}` },
      });
    }

    if (segments.length === 0) {
      throw new Error("发送内容不能为空（需要提供 text、imageWorkspacePaths 或 recordWorkspacePath）");
    }

    const threshold = this.config.longMessageThreshold;
    const shouldSendAsForward = Boolean(
      options.forceForward || (threshold > 0 && cleanText.length >= threshold && !options.recordWorkspacePath),
    );

    if (shouldSendAsForward) {
      try {
        if (!this.selfId) await this.refreshLoginInfo().catch(() => {});
        const chunks = cleanText.match(/[\s\S]{1,1200}/g) ?? (cleanText ? [cleanText] : []);
        const imageSegments = segments.filter(seg => seg.type === "image");
        const forwardNodes = [
          ...chunks.map(chunk => ({
            type: "node",
            data: {
              name: this.selfNickname || "大肥鱼",
              uin: this.selfId || "10000",
              content: [{ type: "text", data: { text: chunk } }],
            },
          })),
          ...imageSegments.map(imgSeg => ({
            type: "node",
            data: {
              name: this.selfNickname || "大肥鱼",
              uin: this.selfId || "10000",
              content: [imgSeg],
            },
          })),
        ];
        const forwardAction = options.chatType === "group" ? "send_group_forward_msg" : "send_private_forward_msg";
        const forwardParams = options.chatType === "group"
          ? { group_id: Number(targetId) || targetId, messages: forwardNodes }
          : { user_id: Number(targetId) || targetId, messages: forwardNodes };
        const result = (await this.call(forwardAction, forwardParams, 25_000, signal)) as { message_id?: number | string } | null;
        if (cleanText) recordOutboundSignature(chatKey, cleanText);
        return {
          sentAs: "forward",
          chatKey,
          messageId: result?.message_id !== undefined ? String(result.message_id) : null,
          redactedSecretsCount: redactedCount,
        };
      } catch (error) {
        if (!(error instanceof OnebotProtocolError && error.retcode === 1404 && !options.forceForward)) {
          const reason = error instanceof Error ? error.message : String(error);
          throw new Error(`合并转发发送未确认，结果可能不确定，请勿自动重试：${reason}`);
        }
      }
    }

    const sendAction = options.chatType === "group" ? "send_group_msg" : "send_private_msg";
    const sendParams = options.chatType === "group"
      ? { group_id: Number(targetId) || targetId, message: segments }
      : { user_id: Number(targetId) || targetId, message: segments };
    const result = (await this.call(sendAction, sendParams, 25_000, signal)) as { message_id?: number | string } | null;
    if (cleanText) recordOutboundSignature(chatKey, cleanText);

    return {
      sentAs: "normal",
      chatKey,
      messageId: result?.message_id !== undefined ? String(result.message_id) : null,
      redactedSecretsCount: redactedCount,
    };
  }

  async sendReaction(
    options: { messageId: string; emojiId: string; groupId?: string; set?: boolean },
    signal?: AbortSignal,
  ) {
    if (this.config.readOnly) throw new Error("当前处于只读潜水模式，禁止发送表情回应");
    const messageId = Number(options.messageId) || options.messageId;
    const emojiId = String(options.emojiId).trim();
    const set = options.set ?? true;
    try {
      await this.call("set_msg_emoji_like", { message_id: messageId, emoji_id: emojiId, set }, 15_000, signal);
      return { ok: true, method: "set_msg_emoji_like", messageId: String(messageId), emojiId };
    } catch (firstError) {
      if (options.groupId) {
        await this.call(
          "set_group_reaction",
          { group_id: Number(options.groupId) || options.groupId, message_id: messageId, code: emojiId, is_add: set },
          15_000,
          signal,
        );
        return { ok: true, method: "set_group_reaction", messageId: String(messageId), emojiId };
      }
      throw firstError;
    }
  }

  async sendPoke(options: { chatType: "private" | "group"; targetId: string; userId?: string }, signal?: AbortSignal) {
    if (this.config.readOnly) throw new Error("当前处于只读潜水模式，禁止发送戳一戳");
    if (options.chatType === "group") {
      const userId = options.userId?.trim();
      if (!userId) throw new Error("群聊戳一戳需要提供被戳群成员的 userId");
      await this.call(
        "group_poke",
        { group_id: Number(options.targetId) || options.targetId, user_id: Number(userId) || userId },
        15_000,
        signal,
      );
      return { ok: true, chatType: "group", groupId: options.targetId, userId };
    }
    const targetUser = options.userId?.trim() || options.targetId.trim();
    await this.call("friend_poke", { user_id: Number(targetUser) || targetUser }, 15_000, signal);
    return { ok: true, chatType: "private", userId: targetUser };
  }

  async deleteMessage(messageId: string, signal?: AbortSignal) {
    if (this.config.readOnly) throw new Error("当前处于只读潜水模式，禁止撤回消息");
    await this.call("delete_msg", { message_id: Number(messageId) || messageId }, 15_000, signal);
    return { ok: true, deletedMessageId: messageId };
  }

  private async fetchOnebotImageBytes(
    rawRef: string,
    signal?: AbortSignal,
  ): Promise<{ bytes: Uint8Array; contentType: string; ext: string }> {
    let downloadUrl = /^https?:\/\//i.test(rawRef) ? rawRef : "";
    let localSourcePath = "";
    if (!downloadUrl) {
      const info = (await this.call("get_image", { file: rawRef }, 20_000, signal)) as { url?: string; file?: string } | null;
      if (info?.url && /^https?:\/\//i.test(info.url)) {
        downloadUrl = info.url;
      } else if (info?.file) {
        localSourcePath = String(info.file);
      }
    }

    let ext = extname(rawRef.split("?")[0] ?? "").toLowerCase();
    if (downloadUrl) {
      const response = await fetch(downloadUrl, {
        signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(20_000)]) : AbortSignal.timeout(20_000),
      });
      if (!response.ok) throw new Error(`下载 QQ 图片失败：HTTP ${response.status}`);
      const contentType = response.headers.get("content-type") ?? "";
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
    if (localSourcePath) {
      throw new Error(`OneBot 未返回可下载的 HTTP 图片 URL，仅返回本地缓存标识：${localSourcePath}`);
    }
    throw new Error(`无法解析图片地址：${rawRef}`);
  }

  async downloadImageToWorkspace(
    options: { imageFileOrUrl: string; savePath?: string; chatType?: "private" | "group" },
    files: ToolFiles,
    signal?: AbortSignal,
  ) {
    const rawRef = options.imageFileOrUrl.trim();
    if (!rawRef) throw new Error("请提供图片标识或 URL（imageFileOrUrl）");

    const { bytes, contentType, ext: safeExt } = await this.fetchOnebotImageBytes(rawRef, signal);
    const hash = createHash("sha256").update(bytes).digest("hex").slice(0, 16);
    let defaultFolder = "tmp";
    if (!options.savePath?.trim() && (!options.chatType || options.chatType === "group")) {
      const classifier = getGlobalImageClassifierHandler();
      if (classifier) {
        const category = await classifier({
          bytes,
          contentType,
          hint: { chatType: "group", filename: rawRef },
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

let sharedManager: OnebotConnectionManager | null = null;

export function getOnebotManager(config: QqOnebotConfig): OnebotConnectionManager {
  if (!sharedManager) {
    sharedManager = new OnebotConnectionManager(config);
  } else {
    sharedManager.updateConfig(config);
  }
  return sharedManager;
}
