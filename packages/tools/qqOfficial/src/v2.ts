import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };

type QqConfig = {
  authMode: "qr" | "credentials";
  appId: string;
  appSecret: string;
  sandbox: boolean;
  ownerOpenid: string;
  modelId: string;
  autoReplyProbability: number;
  proactiveReplyProbability: number;
  proactiveGroupWhitelist: string[];
  redactSecrets: boolean;
  readOnly: boolean;
  stickerReplyRules: JsonValue[];
};

const allowedConfigKeys = new Set([
  "authMode", "appId", "appSecret", "sandbox", "ownerOpenid", "modelId",
  "autoReplyProbability", "proactiveReplyProbability", "proactiveGroupWhitelist",
  "redactSecrets", "readOnly", "stickerReplyRules",
]);

const allActions = [
  "status", "startQr", "connect", "listContacts", "readMessages",
  "readGroupMemory", "downloadImage", "proactiveCheck", "setReplyPolicy",
  "setModel", "sendMessage",
] as const;

const readOnlyActions = allActions.filter(action => action !== "sendMessage");
const chatTypes = new Set(["group", "c2c", "private", "channel", "dms"]);
const allowedArgKeys = new Set([
  "action", "appId", "appSecret", "ownerOpenid", "sandbox", "modelId",
  "autoReplyProbability", "proactiveReplyProbability", "proactiveGroupWhitelist",
  "chatType", "targetId", "groupQuery", "limit", "unreadOnly", "markRead",
  "sinceMinutes", "since", "until", "senderQuery", "keyword",
  "text", "markdown", "replyToMessageId", "imageWorkspacePaths", "imageUrl", "savePath",
  "ratePerHour", "minMessages", "cooldownMinutes", "maxPerHour", "quietStartHour", "quietEndHour", "recordOutcome",
]);

const scopedPathPattern = /^(?!\/)(?!.*[\\:\x00])(?!.*(?:^|\/)\.\.(?:\/|$)).*$/;
const publicHttpsUrlPattern = /^https:\/\/([a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+)(?::([1-9][0-9]{0,4}))?(?:\/[^\s#]*)?$/i;
const base64Alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const maxImageBytes = 20 * 1024 * 1024;
const maxWriteChunkBytes = 768 * 1024;
const maxWriteChunkBase64 = (maxWriteChunkBytes / 3) * 4;

function makeTimeoutSignal(outer: AbortSignal, ms: number): AbortSignal {
  outer.throwIfAborted();
  const ctor = AbortSignal as unknown as { timeout(t: number): AbortSignal; any?(s: AbortSignal[]): AbortSignal };
  const timeout = ctor.timeout(ms);
  return typeof ctor.any === "function" ? ctor.any([outer, timeout]) : timeout;
}

function timeoutOnlySignal(ms: number): AbortSignal {
  return (AbortSignal as unknown as { timeout(t: number): AbortSignal }).timeout(ms);
}

function base64ByteLength(b64: string): number {
  const len = b64.length;
  if (len === 0) return 0;
  if (len % 4 === 0 && !/\s/.test(b64)) {
    const pad = b64.endsWith("==") ? 2 : b64.endsWith("=") ? 1 : 0;
    return (len / 4) * 3 - pad;
  }
  return Uint8Array.fromBase64(b64).length;
}

function validateTargetId(raw: unknown, label: string): string {
  if (typeof raw !== "string") throw new Error(`${label} 必须提供有效的 targetId`);
  const id = raw.trim();
  if (!id || id.length > 200 || id === "." || id === ".." || /[\s\\/\x00-\x1f\x7f]/.test(id)) {
    throw new Error(`${label} 的 targetId 格式无效`);
  }
  return id;
}

function bytesToBase64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const b0 = bytes[i]!;
    const has1 = i + 1 < bytes.length;
    const has2 = i + 2 < bytes.length;
    const triple = (b0 << 16) | ((has1 ? bytes[i + 1]! : 0) << 8) | (has2 ? bytes[i + 2]! : 0);
    out += base64Alphabet[(triple >> 18) & 63]!;
    out += base64Alphabet[(triple >> 12) & 63]!;
    out += has1 ? base64Alphabet[(triple >> 6) & 63]! : "=";
    out += has2 ? base64Alphabet[triple & 63]! : "=";
  }
  return out;
}

function utf8ToBase64(text: string): string {
  const bytes: number[] = [];
  for (let i = 0; i < text.length; i++) {
    let cp = text.charCodeAt(i);
    if (cp >= 0xd800 && cp <= 0xdbff && i + 1 < text.length) {
      const low = text.charCodeAt(i + 1);
      if (low >= 0xdc00 && low <= 0xdfff) {
        cp = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);
        i++;
      } else {
        cp = 0xfffd;
      }
    } else if (cp >= 0xd800 && cp <= 0xdfff) {
      cp = 0xfffd;
    }
    if (cp < 0x80) bytes.push(cp);
    else if (cp < 0x800) bytes.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
    else if (cp < 0x10000) bytes.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
    else bytes.push(0xf0 | (cp >> 18), 0x80 | ((cp >> 12) & 0x3f), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
  }
  return bytesToBase64(new Uint8Array(bytes));
}

function decodeUtf8(base64: string): string {
  return new TextDecoder("utf-8").decode(Uint8Array.fromBase64(base64));
}

function detectImageMime(bytes: Uint8Array): { mimeType: string; ext: string } | null {
  if (bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47
    && bytes[4] === 0x0d && bytes[5] === 0x0a && bytes[6] === 0x1a && bytes[7] === 0x0a) return { mimeType: "image/png", ext: "png" };
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) return { mimeType: "image/jpeg", ext: "jpg" };
  if (bytes.length >= 6 && bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38
    && (bytes[4] === 0x37 || bytes[4] === 0x39) && bytes[5] === 0x61) return { mimeType: "image/gif", ext: "gif" };
  if (bytes.length >= 12 && bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46
    && bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50) return { mimeType: "image/webp", ext: "webp" };
  if (bytes.length >= 2 && bytes[0] === 0x42 && bytes[1] === 0x4d) return { mimeType: "image/bmp", ext: "bmp" };
  return null;
}

function isPublicHttpsUrl(raw: string): boolean {
  if (raw.length < 1 || raw.length > 8192) return false;
  const match = publicHttpsUrlPattern.exec(raw);
  if (!match) return false;
  const host = match[1]!.toLowerCase();
  if (match[2] !== undefined) {
    const port = Number(match[2]);
    if (!Number.isInteger(port) || port < 1 || port > 65535) return false;
  }
  if (!host.includes(".") || host.endsWith(".") || host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host.endsWith(".internal")) return false;
  if (/^[\d.]+$/.test(host) || /^0x[\da-f]+$/i.test(host)) return false;
  return true;
}

function normalizeWorkspacePath(raw: string): string {
  let value = raw.trim();
  while (value.startsWith("./")) value = value.slice(2);
  if (!value || value === "." || value.endsWith("/") || value.length > 4096 || !scopedPathPattern.test(value)) {
    throw new Error(`工作区路径无效：${raw}`);
  }
  return value;
}

function redactOutboundText(text: string): string {
  return text
    .replace(/\b(sk-[A-Za-z0-9_-]{16,}|ghp_[A-Za-z0-9]{20,}|xox[baprs]-[A-Za-z0-9-]{10,})\b/g, "[REDACTED]")
    .replace(/\bBearer\s+[A-Za-z0-9._~+/-]{20,}=*/gi, "Bearer [REDACTED]")
    .replace(/\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/g, "[REDACTED_JWT]")
    .replace(/-----BEGIN [A-Z ]+ PRIVATE KEY-----[\s\S]*?-----END [A-Z ]+ PRIVATE KEY-----/g, "[REDACTED_PRIVATE_KEY]");
}

function validateConfig(config: Record<string, unknown>): QqConfig {
  for (const key of Object.keys(config)) {
    if (!allowedConfigKeys.has(key)) throw new Error("QQ 官方机器人配置包含未知字段");
  }
  const authMode = config.authMode ?? "qr";
  if (authMode !== "qr" && authMode !== "credentials") throw new Error("authMode 必须是 qr 或 credentials");
  const readStr = (key: string, max = 512) => {
    const val = config[key] ?? "";
    if (typeof val !== "string" || val.length > max) throw new Error(`${key} 必须是长度不超过 ${max} 的字符串`);
    return val.trim();
  };
  const readBool = (key: string, fallback: boolean) => {
    const val = config[key] ?? fallback;
    if (typeof val !== "boolean") throw new Error(`${key} 必须是布尔值`);
    return val;
  };
  const readProb = (key: string, fallback: number) => {
    const val = config[key] ?? fallback;
    if (typeof val !== "number" || !Number.isFinite(val) || val < 0 || val > 100) {
      throw new Error(`${key} 必须是 0 到 100 的数字`);
    }
    return Math.round(val);
  };
  const rawWhitelist = config.proactiveGroupWhitelist ?? [];
  if (!Array.isArray(rawWhitelist) || !rawWhitelist.every(item => typeof item === "string" && item.trim().length > 0 && item.length <= 128)) {
    throw new Error("proactiveGroupWhitelist 必须是有效字符串数组");
  }
  const rawStickers = config.stickerReplyRules ?? [];
  if (!Array.isArray(rawStickers) || rawStickers.length > 100) {
    throw new Error("stickerReplyRules 必须是长度不超过 100 的数组");
  }
  return {
    authMode,
    appId: readStr("appId", 128),
    appSecret: readStr("appSecret", 512),
    sandbox: readBool("sandbox", false),
    ownerOpenid: readStr("ownerOpenid", 256),
    modelId: readStr("modelId", 256),
    autoReplyProbability: readProb("autoReplyProbability", 100),
    proactiveReplyProbability: readProb("proactiveReplyProbability", 0),
    proactiveGroupWhitelist: rawWhitelist.map(item => item.trim()),
    redactSecrets: readBool("redactSecrets", true),
    readOnly: readBool("readOnly", false),
    stickerReplyRules: rawStickers as JsonValue[],
  };
}

function buildParameters(readOnly: boolean): JsonObject {
  return {
    type: "object",
    properties: {
      action: { type: "string", enum: [...(readOnly ? readOnlyActions : allActions)], description: "QQ official bot operation." },
      appId: { type: "string", maxLength: 128 },
      appSecret: { type: "string", maxLength: 512 },
      ownerOpenid: { type: "string", maxLength: 256 },
      sandbox: { type: "boolean" },
      modelId: { type: "string", maxLength: 256 },
      autoReplyProbability: { type: "number", minimum: 0, maximum: 100 },
      proactiveReplyProbability: { type: "number", minimum: 0, maximum: 100 },
      proactiveGroupWhitelist: { type: "array", items: { type: "string", maxLength: 128 }, maxItems: 200 },
      chatType: { type: "string", enum: ["group", "c2c", "private", "channel", "dms"], description: "Chat type: group, c2c/private, channel, or dms." },
      targetId: { type: "string", minLength: 1, maxLength: 256, description: "Target chat ID (group_openid, user_openid, channel_id, or guild_id)." },
      groupQuery: { type: "string", maxLength: 200, description: "readGroupMemory only: group name keyword or group_openid." },
      limit: { type: "integer", minimum: 1, maximum: 200, description: "readMessages: max messages to return (1–200). Set according to the triggering user's request; defaults to 30 (or 100 when unreadOnly or a time/sender/keyword filter is provided)." },
      unreadOnly: { type: "boolean", description: "readMessages: unread only. Default false." },
      markRead: { type: "boolean", description: "readMessages: clear unread flags after reading. Default true." },
      sinceMinutes: { type: "integer", minimum: 1, maximum: 10080, description: "readMessages: only read messages from the last N minutes (1–10080)." },
      since: { type: "string", maxLength: 64, description: "readMessages: only read messages at or after this time (ISO-8601 or YYYY-MM-DD HH:mm:ss)." },
      until: { type: "string", maxLength: 64, description: "readMessages: only read messages at or before this time (ISO-8601 or YYYY-MM-DD HH:mm:ss)." },
      senderQuery: { type: "string", maxLength: 128, description: "readMessages: filter messages by sender nickname or openid substring." },
      keyword: { type: "string", maxLength: 128, description: "readMessages: filter messages by text keyword substring." },
      text: { type: "string", maxLength: 10000 },
      markdown: { type: "string", maxLength: 10000 },
      replyToMessageId: { type: "string", maxLength: 256 },
      imageWorkspacePaths: { type: "array", items: { type: "string", maxLength: 4096 }, maxItems: 9 },
      imageUrl: { type: "string", maxLength: 8192 },
      savePath: { type: "string", maxLength: 4096 },
      ratePerHour: { type: "number", minimum: 0, maximum: 60 },
      minMessages: { type: "integer", minimum: 0, maximum: 500 },
      cooldownMinutes: { type: "number", minimum: 0, maximum: 1440 },
      maxPerHour: { type: "integer", minimum: 0, maximum: 60 },
      quietStartHour: { type: "integer", minimum: 0, maximum: 23 },
      quietEndHour: { type: "integer", minimum: 0, maximum: 23 },
      recordOutcome: { type: "string", enum: ["none", "sent", "skipped"] },
    },
    required: ["action"],
    additionalProperties: false,
  };
}

async function kvGetObj(key: string, signal: AbortSignal): Promise<JsonObject> {
  const res = await call("kv.get", { key }, signal);
  if (res.state === "found" && res.value && typeof res.value === "object" && !Array.isArray(res.value)) {
    return res.value as JsonObject;
  }
  return {};
}

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    const cfg = validateConfig(config);

    return [{
      name: "qqOfficial",
      description: `Control the official QQ Bot (API v2 & managed WSS gateway).${cfg.readOnly ? " Read-only mode: sendMessage is disabled." : ""}`,
      parameters: buildParameters(cfg.readOnly),
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (!allowedArgKeys.has(key)) throw new Error(`qqOfficial 不接受字段 ${key}`);
        }
        const action = args.action;
        if (typeof action !== "string" || !allActions.includes(action as (typeof allActions)[number])) {
          throw new Error("无效的 QQ 官方机器人操作 action");
        }
        if (cfg.readOnly && action === "sendMessage") {
          throw new Error("QQ 官方机器人处于只读潜水模式，禁止发送消息");
        }

        if (action === "status") {
          const state = await kvGetObj("qqOfficial.state", signal);
          const payload: JsonObject = {
            authMode: cfg.authMode,
            sandbox: typeof state.sandbox === "boolean" ? state.sandbox : cfg.sandbox,
            connected: state.connected === true,
            phase: typeof state.phase === "string" ? state.phase : "disconnected",
            appId: typeof state.appId === "string" ? state.appId : cfg.appId,
            readOnly: cfg.readOnly,
            hasAccountHandle: typeof state.accountHandle === "string" && state.accountHandle.length > 0,
          };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "startQr") {
          const payload: JsonObject = {
            authMode: "qr",
            phase: "pending_host_qr",
            connected: false,
            message: "请在「设置 → 扩展 → 插件 → QQ 官方机器人」面板中点击扫码授权完成绑定。",
          };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "connect") {
          const appId = typeof args.appId === "string" && args.appId.trim() ? args.appId.trim() : cfg.appId;
          const appSecret = typeof args.appSecret === "string" && args.appSecret.trim() ? args.appSecret.trim() : cfg.appSecret;
          const sandbox = typeof args.sandbox === "boolean" ? args.sandbox : cfg.sandbox;
          const origin = sandbox ? "https://sandbox.api.sgroup.qq.com" : "https://api.sgroup.qq.com";
          if (!appId) throw new Error("连接 QQ 官方机器人需要提供 appId");

          const state = await kvGetObj("qqOfficial.state", signal);
          let accountHandle = typeof state.accountHandle === "string" ? state.accountHandle : "";
          const stateAppId = typeof state.appId === "string" ? state.appId : "";
          const stateSandbox = typeof state.sandbox === "boolean" ? state.sandbox : undefined;
          if (appSecret) {
            // 僅將不透明憑證句柄存入實例狀態，絕不把明文 appSecret 寫入 KV 或回傳結果。
            accountHandle = await call("secretStore.bind", { account: appId, origin, secret: appSecret }, signal);
          } else if (accountHandle && ((stateAppId && stateAppId !== appId) || (stateSandbox !== undefined && stateSandbox !== sandbox))) {
            throw new Error("切换 appId 或沙箱环境时必须重新提供 AppSecret 或重新扫码授权");
          }
          if (!accountHandle) throw new Error("缺少已绑定的机器人凭证，请先扫码授权或配置 AppSecret");

          const gwRes = await call("fetch", {
            url: `${origin}/gateway`,
            method: "GET",
            headers: { accept: "application/json" },
            credential: { kind: "pluginAccount", handle: accountHandle },
          }, makeTimeoutSignal(signal, 15000));
          if (gwRes.status < 200 || gwRes.status >= 300) {
            throw new Error(`获取 QQ 网关地址失败（HTTP ${gwRes.status}）`);
          }
          const gwBody = JSON.parse(decodeUtf8(gwRes.body)) as { url?: unknown };
          if (typeof gwBody?.url !== "string" || !gwBody.url.startsWith("wss://")) {
            throw new Error("QQ 网关返回了无效的 WSS 地址");
          }

          const socketId = await call("socket.open", {
            url: gwBody.url,
            credential: { kind: "pluginAccount", handle: accountHandle },
          }, signal);
          await call("socket.authenticate", {
            socket: socketId,
            accountHandle,
            exchange: "identify",
            parameters: { intents: (1 << 25) | (1 << 30), shard: [0, 1] },
          }, signal);

          const nextState: JsonObject = {
            appId,
            sandbox,
            accountHandle,
            socketId,
            connected: true,
            phase: "connected",
            updatedAt: Date.now(),
          };
          await call("kv.set", { key: "qqOfficial.state", value: nextState }, signal);
          const payload: JsonObject = {
            connected: true,
            phase: "connected",
            appId,
            sandbox,
            socketId,
          };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "listContacts") {
          const contacts = await kvGetObj("qqOfficial.contacts", signal);
          return { content: [{ type: "text", text: JSON.stringify(contacts, null, 2) }], details: contacts };
        }

        if (action === "readMessages") {
          const parseBoundary = (raw: unknown, label: string, endOfDay = false): number | undefined => {
            if (raw === undefined) return undefined;
            if (typeof raw !== "string" || !raw.trim() || raw.length > 64) {
              throw new Error(`${label} 时间格式无效，请使用 ISO-8601 或 YYYY-MM-DD HH:mm:ss`);
            }
            const trimmed = raw.trim();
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
          };
          if (args.chatType !== undefined && (typeof args.chatType !== "string" || !chatTypes.has(args.chatType))) {
            throw new Error("readMessages 的 chatType 无效");
          }
          if (args.unreadOnly !== undefined && typeof args.unreadOnly !== "boolean") {
            throw new Error("unreadOnly 必须是布尔值");
          }
          if (args.markRead !== undefined && typeof args.markRead !== "boolean") {
            throw new Error("markRead 必须是布尔值");
          }
          if (args.senderQuery !== undefined && (typeof args.senderQuery !== "string" || args.senderQuery.length > 128)) {
            throw new Error("senderQuery 必须是长度不超过 128 的字符串");
          }
          if (args.keyword !== undefined && (typeof args.keyword !== "string" || args.keyword.length > 128)) {
            throw new Error("keyword 必须是长度不超过 128 的字符串");
          }
          const sinceMinutes = args.sinceMinutes !== undefined
            ? (() => {
                if (typeof args.sinceMinutes !== "number" || !Number.isInteger(args.sinceMinutes) || args.sinceMinutes < 1 || args.sinceMinutes > 10080) {
                  throw new Error("sinceMinutes 必须是 1 到 10080 的整数");
                }
                return args.sinceMinutes;
              })()
            : undefined;
          let sinceMs = sinceMinutes !== undefined ? Date.now() - sinceMinutes * 60_000 : undefined;
          const parsedSince = parseBoundary(args.since, "since", false);
          if (parsedSince !== undefined) sinceMs = sinceMs !== undefined ? Math.max(sinceMs, parsedSince) : parsedSince;
          const untilMs = parseBoundary(args.until, "until", true);
          if (sinceMs !== undefined && untilMs !== undefined && sinceMs > untilMs) {
            throw new Error("读取时间范围无效：since 不能晚于 until");
          }
          const senderNeedle = typeof args.senderQuery === "string" ? args.senderQuery.trim().toLowerCase() : "";
          const keywordNeedle = typeof args.keyword === "string" ? args.keyword.trim().toLowerCase() : "";
          const filterChatType = typeof args.chatType === "string"
            ? (args.chatType === "private" ? "c2c" : args.chatType)
            : undefined;
          const unreadOnly = args.unreadOnly === true;
          const hasFilter = Boolean(unreadOnly || sinceMs !== undefined || untilMs !== undefined || senderNeedle || keywordNeedle);
          const defaultLimit = hasFilter ? 100 : 30;
          const limit = args.limit === undefined
            ? defaultLimit
            : typeof args.limit === "number" && Number.isInteger(args.limit) && args.limit >= 1 && args.limit <= 200
              ? args.limit
              : (() => { throw new Error("limit 必须是 1 到 200 的整数"); })();
          const store = await kvGetObj("qqOfficial.messages", signal);
          const all = Array.isArray(store.items) ? store.items : [];
          const targetId = args.targetId !== undefined ? validateTargetId(args.targetId, "readMessages") : "";
          const matched = all.filter(item => {
            if (!item || typeof item !== "object" || Array.isArray(item)) return false;
            const m = item as Record<string, unknown>;
            const normalizedItemChatType = m.chatType === "private" ? "c2c" : m.chatType;
            if (filterChatType && normalizedItemChatType !== filterChatType) return false;
            if (targetId && m.targetId !== targetId) return false;
            if (unreadOnly && m.read === true) return false;
            const ts = typeof m.timestamp === "number" ? m.timestamp : typeof m.timestamp === "string" ? Date.parse(m.timestamp) : NaN;
            if (sinceMs !== undefined && (!Number.isFinite(ts) || ts < sinceMs)) return false;
            if (untilMs !== undefined && (!Number.isFinite(ts) || ts > untilMs)) return false;
            if (senderNeedle) {
              const name = typeof m.senderName === "string" ? m.senderName.toLowerCase() : "";
              const sid = typeof m.senderId === "string" ? m.senderId.toLowerCase() : "";
              if (!name.includes(senderNeedle) && !sid.includes(senderNeedle)) return false;
            }
            if (keywordNeedle) {
              const bodyText = typeof m.text === "string" ? m.text.toLowerCase() : "";
              if (!bodyText.includes(keywordNeedle)) return false;
            }
            return true;
          });
          const selected = matched.slice(-limit);
          if (args.markRead !== false && selected.some(item => (item as Record<string, unknown>).read !== true)) {
            const selectedSet = new Set(selected);
            const updated = all.map(item => (selectedSet.has(item) && item && typeof item === "object" && !Array.isArray(item)
              ? { ...(item as JsonObject), read: true }
              : item)) as JsonValue[];
            await call("kv.set", { key: "qqOfficial.messages", value: { ...store, items: updated } }, signal);
          }
          const payload: JsonObject = {
            messages: selected as JsonValue[],
            total: selected.length,
            totalMatched: matched.length,
            truncated: matched.length > selected.length,
            appliedLimit: limit,
          };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "readGroupMemory") {
          const memory = await kvGetObj("qqOfficial.groupMemory", signal);
          const targetId = args.targetId !== undefined ? validateTargetId(args.targetId, "readGroupMemory") : "";
          const payload: JsonObject = targetId ? { targetId, memory: (memory[targetId] ?? null) as JsonValue } : memory;
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "setReplyPolicy") {
          const policy = await kvGetObj("qqOfficial.policy", signal);
          if (args.autoReplyProbability !== undefined) {
            if (typeof args.autoReplyProbability !== "number" || !Number.isFinite(args.autoReplyProbability) || args.autoReplyProbability < 0 || args.autoReplyProbability > 100) {
              throw new Error("autoReplyProbability 必须是 0 到 100 的数字");
            }
            policy.autoReplyProbability = Math.round(args.autoReplyProbability);
          }
          if (args.proactiveReplyProbability !== undefined) {
            if (typeof args.proactiveReplyProbability !== "number" || !Number.isFinite(args.proactiveReplyProbability) || args.proactiveReplyProbability < 0 || args.proactiveReplyProbability > 100) {
              throw new Error("proactiveReplyProbability 必须是 0 到 100 的数字");
            }
            policy.proactiveReplyProbability = Math.round(args.proactiveReplyProbability);
          }
          if (args.proactiveGroupWhitelist !== undefined) {
            if (
              !Array.isArray(args.proactiveGroupWhitelist)
              || args.proactiveGroupWhitelist.length > 200
              || !args.proactiveGroupWhitelist.every(v => typeof v === "string" && v.trim().length > 0 && v.trim().length <= 128)
            ) {
              throw new Error("proactiveGroupWhitelist 必须是最多 200 项且每项不超过 128 字符的非空字符串数组");
            }
            policy.proactiveGroupWhitelist = args.proactiveGroupWhitelist.map(v => v.trim());
          }
          await call("kv.set", { key: "qqOfficial.policy", value: policy }, signal);
          return { content: [{ type: "text", text: JSON.stringify(policy, null, 2) }], details: policy };
        }

        if (action === "setModel") {
          if (typeof args.modelId !== "string" || args.modelId.length > 256) throw new Error("modelId 必须是字符串");
          const modelId = args.modelId.trim();
          if (modelId) {
            const catalog = await call("service", { service: "modelCatalog", action: "list", args: {} }, signal);
            const items = Array.isArray(catalog) ? catalog : [];
            const exists = items.some(item => item && typeof item === "object" && ((item as Record<string, unknown>).id === modelId || (item as Record<string, unknown>).modelId === modelId));
            if (!exists) throw new Error(`模型 ${modelId} 不在当前可用模型目录中`);
          }
          const policy = await kvGetObj("qqOfficial.policy", signal);
          policy.modelId = modelId;
          await call("kv.set", { key: "qqOfficial.policy", value: policy }, signal);
          const payload: JsonObject = { modelId };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "proactiveCheck") {
          const targetId = validateTargetId(args.targetId, "proactiveCheck");
          const cooldownMinutes = typeof args.cooldownMinutes === "number" && Number.isFinite(args.cooldownMinutes) && args.cooldownMinutes >= 0 ? args.cooldownMinutes : 30;
          const maxPerHour = typeof args.maxPerHour === "number" && Number.isInteger(args.maxPerHour) && args.maxPerHour >= 0 ? args.maxPerHour : 2;
          const now = Date.now();
          const policy = await kvGetObj("qqOfficial.policy", signal);
          const effectiveProbability = typeof policy.proactiveReplyProbability === "number"
            ? policy.proactiveReplyProbability
            : cfg.proactiveReplyProbability;
          const effectiveWhitelist = Array.isArray(policy.proactiveGroupWhitelist)
            ? policy.proactiveGroupWhitelist.filter((v): v is string => typeof v === "string" && v.trim().length > 0)
            : cfg.proactiveGroupWhitelist;
          const stats = await kvGetObj(`qqOfficial.proactive.${targetId}`, signal);
          let lastSentAt = typeof stats.lastSentAt === "number" ? stats.lastSentAt : 0;
          const recentTimestamps = Array.isArray(stats.sentTimestamps)
            ? stats.sentTimestamps.filter((v): v is number => typeof v === "number" && now - v < 3600_000)
            : [];
          if (args.recordOutcome === "sent") {
            lastSentAt = now;
            recentTimestamps.push(now);
            await call("kv.set", { key: `qqOfficial.proactive.${targetId}`, value: { lastSentAt: now, sentTimestamps: recentTimestamps } }, signal);
          }
          const inCooldown = lastSentAt > 0 && now - lastSentAt < cooldownMinutes * 60_000;
          const hourlyFull = recentTimestamps.length >= maxPerHour;
          const allow = !inCooldown && !hourlyFull && effectiveProbability > 0 && effectiveWhitelist.includes(targetId);
          const payload: JsonObject = {
            targetId,
            allow,
            reason: allow ? "eligible" : inCooldown ? "cooldown" : hourlyFull ? "hourlyLimit" : "policyDisabled",
            sentLastHour: recentTimestamps.length,
          };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "downloadImage") {
          if (typeof args.imageUrl !== "string" || !isPublicHttpsUrl(args.imageUrl.trim())) {
            throw new Error("imageUrl 须为公开 HTTPS 图片地址");
          }
          const opened = await call("fetch.stream", {
            url: args.imageUrl.trim(),
            method: "GET",
            headers: { accept: "image/png, image/jpeg, image/webp, image/gif, image/bmp, */*;q=0.1" },
          }, makeTimeoutSignal(signal, 20000));
          if (opened.status < 200 || opened.status >= 300) {
            await call("fetch.close", { stream: opened.stream }, timeoutOnlySignal(3000)).catch(() => {});
            throw new Error(`下载 QQ 图片失败（HTTP ${opened.status}）`);
          }

          let totalBytes = 0;
          let targetRel = "";
          let img: { mimeType: string; ext: string } | null = null;
          let writtenFirst = false;
          const pendingHeader: Uint8Array[] = [];
          let pendingHeaderLen = 0;

          const writeBase64Chunk = async (b64: string) => {
            if (b64.length === 0) return;
            if (b64.length % 4 !== 0 || /\s/.test(b64)) {
              const decoded = Uint8Array.fromBase64(b64);
              for (let off = 0; off < decoded.length; off += maxWriteChunkBytes) {
                const sub = decoded.subarray(off, Math.min(off + maxWriteChunkBytes, decoded.length));
                await call("fs.write", {
                  path: { root: "workspace", relative: targetRel },
                  body: bytesToBase64(sub),
                  mode: writtenFirst ? "append" : "exclusive",
                }, signal);
                writtenFirst = true;
              }
              return;
            }
            for (let off = 0; off < b64.length; off += maxWriteChunkBase64) {
              const sub = b64.slice(off, Math.min(off + maxWriteChunkBase64, b64.length));
              await call("fs.write", {
                path: { root: "workspace", relative: targetRel },
                body: sub,
                mode: writtenFirst ? "append" : "exclusive",
              }, signal);
              writtenFirst = true;
            }
          };

          const prepareTarget = async (headerBytes: Uint8Array): Promise<{ mimeType: string; ext: string }> => {
            const detected = detectImageMime(headerBytes);
            if (!detected) throw new Error("仅支持 PNG/JPEG/WebP/GIF/BMP 图片格式");
            targetRel = typeof args.savePath === "string" && args.savePath.trim()
              ? normalizeWorkspacePath(args.savePath)
              : `tmp/qq_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}.${detected.ext}`;
            const slash = targetRel.lastIndexOf("/");
            if (slash > 0) {
              await call("fs.mkdir", { path: { root: "workspace", relative: targetRel.slice(0, slash) }, recursive: true }, signal);
            }
            return detected;
          };

          const flushPendingHeader = async () => {
            if (pendingHeaderLen === 0) return;
            const combined = new Uint8Array(pendingHeaderLen);
            let off = 0;
            for (const part of pendingHeader) {
              combined.set(part, off);
              off += part.length;
            }
            pendingHeader.length = 0;
            pendingHeaderLen = 0;
            await call("fs.write", {
              path: { root: "workspace", relative: targetRel },
              body: bytesToBase64(combined),
              mode: writtenFirst ? "append" : "exclusive",
            }, signal);
            writtenFirst = true;
          };

          try {
            while (true) {
              signal.throwIfAborted();
              const piece = await call("fetch.read", { stream: opened.stream }, signal);
              const rawB64 = piece.data ?? "";
              if (rawB64.length > 0) {
                const chunkBytes = base64ByteLength(rawB64);
                if (chunkBytes > 0) {
                  totalBytes += chunkBytes;
                  if (totalBytes > maxImageBytes) throw new Error("图片为空或超过 20 MB 上限");
                  if (!img) {
                    if (pendingHeaderLen + chunkBytes < 12) {
                      pendingHeader.push(Uint8Array.fromBase64(rawB64));
                      pendingHeaderLen += chunkBytes;
                    } else {
                      const prefixB64 = rawB64.length >= 16 && rawB64.length % 4 === 0 && !/\s/.test(rawB64)
                        ? rawB64.slice(0, 16)
                        : rawB64;
                      const prefixBytes = Uint8Array.fromBase64(prefixB64);
                      const probe = new Uint8Array(Math.min(12, pendingHeaderLen + prefixBytes.length));
                      let off = 0;
                      for (const part of pendingHeader) {
                        probe.set(part, off);
                        off += part.length;
                      }
                      probe.set(prefixBytes.subarray(0, probe.length - off), off);
                      img = await prepareTarget(probe);
                      await flushPendingHeader();
                      await writeBase64Chunk(rawB64);
                    }
                  } else {
                    await writeBase64Chunk(rawB64);
                  }
                }
              }
              if (piece.end) break;
            }
            if (!img) {
              if (pendingHeaderLen === 0) throw new Error("图片为空或超过 20 MB 上限");
              const combined = new Uint8Array(pendingHeaderLen);
              let off = 0;
              for (const part of pendingHeader) {
                combined.set(part, off);
                off += part.length;
              }
              img = await prepareTarget(combined);
              await flushPendingHeader();
            }
          } catch (err) {
            if (writtenFirst && targetRel) {
              await call("fs.remove", { path: { root: "workspace", relative: targetRel }, recursive: false }, timeoutOnlySignal(3000)).catch(() => {});
            }
            throw err;
          } finally {
            await call("fetch.close", { stream: opened.stream }, timeoutOnlySignal(3000)).catch(() => {});
          }

          const payload: JsonObject = { path: targetRel, mimeType: img.mimeType, bytes: totalBytes };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        // sendMessage
        const chatType = args.chatType;
        const targetId = validateTargetId(args.targetId, "sendMessage");
        if (typeof chatType !== "string" || !chatTypes.has(chatType)) throw new Error("sendMessage 必须提供有效的 chatType");
        const hasText = typeof args.text === "string" && args.text.trim().length > 0;
        const hasMarkdown = typeof args.markdown === "string" && args.markdown.trim().length > 0;
        if (!hasText && !hasMarkdown) throw new Error("sendMessage 必须提供 text 或 markdown 内容");
        if (hasText && hasMarkdown) throw new Error("sendMessage 不能同时提供 text 和 markdown");
        const rawText = hasMarkdown ? (args.markdown as string) : (args.text as string);
        const content = cfg.redactSecrets ? redactOutboundText(rawText) : rawText;

        const state = await kvGetObj("qqOfficial.state", signal);
        const accountHandle = typeof state.accountHandle === "string" ? state.accountHandle : "";
        if (!accountHandle) throw new Error("尚未连接 QQ 官方机器人，请先执行 action=\"connect\"");
        const effectiveSandbox = typeof state.sandbox === "boolean" ? state.sandbox : cfg.sandbox;
        const apiOrigin = effectiveSandbox ? "https://sandbox.api.sgroup.qq.com" : "https://api.sgroup.qq.com";
        const encodedTarget = encodeURIComponent(targetId);
        const endpoint = chatType === "group"
          ? `${apiOrigin}/v2/groups/${encodedTarget}/messages`
          : chatType === "c2c" || chatType === "private"
            ? `${apiOrigin}/v2/users/${encodedTarget}/messages`
            : chatType === "dms"
              ? `${apiOrigin}/dms/${encodedTarget}/messages`
              : `${apiOrigin}/channels/${encodedTarget}/messages`;
        const reqBody: JsonObject = {
          ...(hasMarkdown ? { msg_type: 2, markdown: { content } } : { msg_type: 0, content }),
          ...(typeof args.replyToMessageId === "string" && args.replyToMessageId.trim() ? { msg_id: args.replyToMessageId.trim() } : {}),
        };
        const sendRes = await call("fetch", {
          url: endpoint,
          method: "POST",
          headers: { "content-type": "application/json", accept: "application/json" },
          body: utf8ToBase64(JSON.stringify(reqBody)),
          credential: { kind: "pluginAccount", handle: accountHandle },
        }, makeTimeoutSignal(signal, 15000));
        if (sendRes.status < 200 || sendRes.status >= 300) {
          throw new Error(`发送 QQ 消息失败（HTTP ${sendRes.status}）`);
        }
        const parsed = JSON.parse(decodeUtf8(sendRes.body)) as JsonValue;
        const payload: JsonObject = { sent: true, chatType, targetId, response: parsed };
        return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
      },
    }];
  },
};

export default plugin;
