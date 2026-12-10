import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { createSafeOutboundFetch, readResponseTextLimited } from "@coda/identity/oidc";
import { z } from "zod";
import type { CloudIdentity } from "@/utils/cloud/identity";

// 浏览器接力入口：跨端接力由独立的中继服务（apps/relay）承担，只依赖 SSO；线上 Web 只是浏览器的可选入口。
// 设备列表与开关用当前工作台登录会话的访问令牌直接调用中继服务；进入时签发 60 秒内有效、只能用一次的进入票据，
// 中继立即经 renew 换成 5 分钟的浏览器票据，之后写请求每次、读请求过期后回到这里续签（实时核验工作台会话）。
// 票据以 AES-256-GCM 密封，密钥 CODA_RELAY_TICKET_SECRET 与中继服务的 RELAY_TICKET_SECRET 相同。

const ticketMs = 5 * 60_000;
const enterMs = 60_000;
const renewWindowMs = 12 * 60 * 60_000;
const originCacheMs = 60_000;
// 刚开启接力时电脑回报需要几秒；进入前最多等 8 秒。
const waitMs = 8_000;
const maxRelayResponseBytes = 1024 * 1024;

const deviceSchema = z.object({
  id: z.uuid(),
  name: z.string().min(1).max(120),
  appVersion: z.string().max(64),
  online: z.boolean(),
  enabled: z.boolean(),
  primary: z.boolean(),
  primaryDirectory: z.string().max(4096),
  lanAddresses: z.array(z.string().max(128)).max(16),
  lanCertificate: z.string().max(8192).optional(),
  lastSeenAt: z.number(),
});
const listSchema = z.object({ devices: z.array(deviceSchema).max(32) });
const metaSchema = z.object({
  relay: z.object({
    mode: z.enum(["server", "worker"]),
    workerOrigin: z.string().max(2048).default(""),
  }).optional(),
});

function isAllowedRelayOrigin(value: string): boolean {
  let url: URL;
  try { url = new URL(value); } catch { return false; }
  const isLoopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if (url.origin !== value || url.username || url.password || url.search || url.hash || url.pathname !== "/") return false;
  return isLoopback
    ? process.env.NODE_ENV !== "production" && (url.protocol === "https:" || url.protocol === "http:")
    : url.protocol === "https:";
}

export type RelayDevice = z.infer<typeof deviceSchema>;
type Ticket = { r: "enter" | "client"; u: string; d: string; s?: string; n?: string; e: number };

function fail(message: string, status: number) {
  return Object.assign(new Error(message), { status });
}

export function createCloudRelay(identity: CloudIdentity, ticketSecret = "", serverOrigin = "") {
  const ticketKey = /^[a-f0-9]{64}$/i.test(ticketSecret) ? Buffer.from(ticketSecret, "hex") : undefined;
  const ticketAad = Buffer.from("codaRelayTicket");
  const consumedEnters = new Map<string, number>();
  const fetchers = new Map<string, typeof fetch>();
  let originCache: { value: string; at: number } | undefined;

  function seal(ticket: Ticket) {
    if (!ticketKey) throw fail("服务器未配置接力票据密钥，请联系管理员", 503);
    const iv = randomBytes(12);
    const cipher = createCipheriv("aes-256-gcm", ticketKey, iv);
    cipher.setAAD(ticketAad);
    const body = Buffer.concat([cipher.update(JSON.stringify(ticket), "utf8"), cipher.final(), cipher.getAuthTag()]);
    return `v1.${iv.toString("base64url")}.${body.toString("base64url")}`;
  }

  function unseal(raw: string): Ticket | null {
    const [version, ivPart, bodyPart, extra] = raw.split(".");
    if (!ticketKey || version !== "v1" || !ivPart || !bodyPart || extra !== undefined) return null;
    try {
      const iv = Buffer.from(ivPart, "base64url");
      const body = Buffer.from(bodyPart, "base64url");
      if (iv.length !== 12 || body.length <= 16) return null;
      const decipher = createDecipheriv("aes-256-gcm", ticketKey, iv);
      decipher.setAAD(ticketAad);
      decipher.setAuthTag(body.subarray(body.length - 16));
      return JSON.parse(Buffer.concat([decipher.update(body.subarray(0, body.length - 16)), decipher.final()]).toString("utf8")) as Ticket;
    } catch { return null; }
  }

  // 中继服务地址由 SSO 公开元数据 `/api/meta` 下发，60 秒缓存；读取失败时沿用上次结果。
  async function origin() {
    if (originCache && Date.now() - originCache.at < originCacheMs) return originCache.value;
    try {
      const response = await identity.fetchRequest(`${identity.ssoOrigin}/api/meta`, {
        headers: { Accept: "application/json" }, redirect: "error",
      });
      const parsed = metaSchema.safeParse(await response.json());
      const relay = parsed.success ? parsed.data.relay : undefined;
      const value = relay?.mode === "worker"
        ? relay.workerOrigin.trim().replace(/\/$/, "")
        : relay?.mode === "server"
          ? serverOrigin.trim().replace(/\/$/, "")
          : "";
      if (!response.ok || !isAllowedRelayOrigin(value)) throw new Error("读取接力服务地址失败");
      originCache = { value, at: Date.now() };
      return value;
    } catch {
      if (originCache) return originCache.value;
      throw fail("服务暂时不可用，请稍后再试", 503);
    }
  }

  async function call(accessToken: string, path: string, body?: unknown): Promise<unknown> {
    const target = await origin();
    let fetcher = fetchers.get(target);
    if (!fetcher) fetchers.set(target, fetcher = createSafeOutboundFetch([target], maxRelayResponseBytes, { timeoutMs: 20000 }));
    let response: Response;
    let text: string;
    try {
      response = await fetcher(`${target}${path}`, {
        method: body === undefined ? "GET" : "POST",
        headers: {
          Authorization: `Bearer ${accessToken}`,
          Accept: "application/json",
          ...(body === undefined ? {} : { "Content-Type": "application/json", Origin: target }),
        },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
        redirect: "error",
      });
      text = await readResponseTextLimited(response, maxRelayResponseBytes);
    } catch { throw fail("服务暂时不可用，请稍后再试", 503); }
    type Envelope = { code?: number; data?: unknown; message?: string };
    let result: Envelope | null = null;
    try { result = JSON.parse(text) as Envelope; } catch { result = null; }
    if (!response.ok || result?.code !== 200) {
      throw fail(result?.message || "接力服务请求未完成", response.status >= 400 ? response.status : 502);
    }
    return result.data;
  }

  async function list(accessToken: string): Promise<RelayDevice[]> {
    const parsed = listSchema.safeParse(await call(accessToken, "/__relay/devices"));
    if (!parsed.success) throw fail("接力服务返回的数据无效", 502);
    return parsed.data.devices;
  }

  async function setEnabled(accessToken: string, deviceId: string, enabled: boolean): Promise<RelayDevice> {
    const parsed = deviceSchema.safeParse(await call(accessToken, "/__relay/toggle", { deviceId, enabled }));
    if (!parsed.success) throw fail("接力服务返回的数据无效", 502);
    return parsed.data;
  }

  async function waitAvailable(accessToken: string, deviceId: string) {
    const normalizedId = deviceId.toLowerCase();
    for (let waited = 0; ; waited += 500) {
      const device = (await list(accessToken)).find(item => item.id === normalizedId);
      if (device?.online && device.enabled) return true;
      if (!device?.online || waited >= waitMs) return false;
      await new Promise(resolve => setTimeout(resolve, 500));
    }
  }

  // 一次性进入票据：中继服务立即经 renew 换成浏览器票据。
  function issueEnter(userId: string, deviceId: string, sessionId: string) {
    return seal({ r: "enter", u: userId, d: deviceId.toLowerCase(), s: sessionId, n: crypto.randomUUID(), e: Date.now() + enterMs });
  }

  // 中继服务续签浏览器票据：每次都按工作台登录会话实时核验（含 introspect），登出或停用后立即失效。
  async function renew(raw: string) {
    const ticket = unseal(raw);
    const now = Date.now();
    if (!ticket || (ticket.r !== "enter" && ticket.r !== "client") || !ticket.s) throw fail("接力凭据无效，请回到线上 Web 重新进入", 401);
    for (const [nonce, expiresAt] of consumedEnters) if (expiresAt <= now) consumedEnters.delete(nonce);
    if (ticket.r === "enter") {
      if (ticket.e <= now || !ticket.n || consumedEnters.has(ticket.n)) throw fail("进入链接已失效，请回到线上 Web 重新进入", 401);
      consumedEnters.set(ticket.n, ticket.e);
    } else if (ticket.e <= now - renewWindowMs) throw fail("接力已过期，请回到线上 Web 重新进入", 401);
    const session = await identity.authenticateStoredSession(ticket.s, { requireIntrospect: true });
    if (session.userId !== ticket.u) throw fail("登录账号已变化，请回到线上 Web 重新进入", 401);
    const expiresAt = now + ticketMs;
    return { ticket: seal({ r: "client", u: ticket.u, d: ticket.d, s: ticket.s, e: expiresAt }), expiresAt };
  }

  return { origin, list, setEnabled, waitAvailable, issueEnter, renew };
}

export type CloudRelay = ReturnType<typeof createCloudRelay>;
