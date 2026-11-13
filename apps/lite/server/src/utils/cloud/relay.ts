import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import type { IncomingMessage, Server } from "node:http";
import type { Duplex } from "node:stream";
import type { Request, Response } from "express";
import { WebSocketServer, type WebSocket } from "ws";
import { z } from "zod";
import type { CloudIdentity } from "@/utils/cloud/identity";

// 云端接力中继：工程文件只在桌面本机。桌面登录后主动连一条 WebSocket 到这里并保持；同一账号的线上 Web（含手机浏览器）
// 选择这台电脑后，页面与接口请求按帧在这条连接上多路复用转给桌面执行，响应边到边转。中继只在内存中转发，不保存任何内容。
// 帧协议参照 yetone/alma-relay（MIT）的 protocol 2：JSON 控制帧，加二进制数据帧 [kind:u8][idLen:u8][id][payload]。
// 管理员可在 SSO 后台把链路切到 Cloudflare Workers（apps/lite/relayWorker）：这里仍负责电脑在线状态、开关与鉴权，
// 并为 Worker 签发短期票据（AES-256-GCM 密封，密钥 CODA_RELAY_TICKET_SECRET 与 Worker 共享）；数据改经 Worker 转发。

const agentPath = "/api/cloud/relay/agent";
// 连接后 10 秒内必须注册；桌面每 4 分钟用新令牌重新核验一次，超过 10 分钟未核验或 90 秒没有任何帧即断开。
const registerMs = 10_000;
const authWindowMs = 10 * 60_000;
const silenceMs = 90_000;
// 请求发完后等待响应头的上限（模型生成可能较慢地开始输出）。
const headMs = 120_000;
const configMs = 10_000;
const chunkBytes = 256 * 1024;
// 每个请求未被桌面消费的上传字节上限：桌面消费慢时暂停读取浏览器上传，不把内容堆在中继内存里。
const windowBytes = 4 * 1024 * 1024;
const maxBodyBytes = 200 * 1024 * 1024;
const maxRequestsPerDevice = 256;
const maxDevicesPerUser = 10;
const chunkFrame = 1;
const bodyFrame = 2;
// 票据：电脑与浏览器各 5 分钟，到期后由 Worker 回到这里实时核验续签；进入链接 60 秒且只能用一次；浏览器票据过期 12 小时后不再续签。
const ticketMs = 5 * 60_000;
const enterMs = 60_000;
const renewWindowMs = 12 * 60 * 60_000;
const routeCacheMs = 30_000;

// 转给桌面的请求头：内容协商、范围请求、页面来源与 Coda Bot 自有头；不转发 Cookie 与 Authorization。
// 页面来源由桌面核对是本站后改写为本机地址，满足桌面接口的同源校验。
const forwardRequestHeaders = new Set(["accept", "accept-language", "content-type", "content-length", "range", "if-none-match", "if-modified-since", "origin", "referer"]);
const forwardResponseHeaders = new Set(["content-type", "content-length", "content-range", "accept-ranges", "content-disposition", "cache-control", "etag", "last-modified", "location", "x-content-type-options", "content-security-policy"]);

const tokenSchema = z.string().min(16).max(16384);
const rawLanAddressSchema = z.string().max(128);
const httpsLanAddressSchema = z.string().max(128).regex(/^https:\/\/(?:\d{1,3}\.){3}\d{1,3}:\d{1,5}$/);
const lanCertificateSchema = z
  .string()
  .min(128)
  .max(8192)
  .regex(/^-----BEGIN CERTIFICATE-----[\r\n]+[\s\S]+[\r\n]+-----END CERTIFICATE-----[\r\n]*$/);
const lanTlsSchema = z.object({
  certificate: lanCertificateSchema,
  addresses: z.array(httpsLanAddressSchema).max(16),
});
// 注册和状态帧允许新客户端附带额外元数据；已知身份、开关与地址字段仍逐项校验。
// 旧中继使用 strictObject 会在认证前拒绝 primary/lanAddresses，必须随客户端协议同步部署。
const registerSchema = z.object({
  t: z.literal("register"),
  idScheme: z.number().int().optional(),
  token: tokenSchema,
  deviceId: z.uuid(),
  name: z.string().trim().min(1).max(100),
  appVersion: z.string().max(64).regex(/^[\w.+-]*$/),
  enabled: z.boolean(),
  primary: z.boolean().optional(),
  primaryDirectory: z.string().max(4096).optional(),
  lanAddresses: z.array(rawLanAddressSchema).max(16).optional(),
  lanCertificate: lanCertificateSchema.optional(),
  lanTls: lanTlsSchema.optional(),
});
const frameSchema = z.discriminatedUnion("t", [
  z.object({ t: z.literal("auth"), token: tokenSchema }),
  z.object({ t: z.literal("ping") }),
  z.object({
    t: z.literal("state"),
    enabled: z.boolean(),
    worker: z.boolean().optional(),
    primary: z.boolean().optional(),
    primaryDirectory: z.string().max(4096).optional(),
    lanAddresses: z.array(rawLanAddressSchema).max(16).optional(),
    lanCertificate: lanCertificateSchema.optional(),
    lanTls: lanTlsSchema.optional(),
    id: z.uuid().optional(),
  }),
  z.object({ t: z.literal("ticket"), id: z.uuid() }),
  z.object({ t: z.literal("hres"), id: z.uuid(), status: z.number().int().min(100).max(599), headers: z.record(z.string().max(128), z.string().max(8192)) }),
  z.object({ t: z.literal("hend"), id: z.uuid() }),
  z.object({ t: z.literal("herr"), id: z.uuid(), message: z.string().max(500) }),
  z.object({ t: z.literal("hack"), id: z.uuid(), n: z.number().int().positive() }),
]);

export type RelayRoute = { mode: "server" | "worker"; workerOrigin: string };
type Ticket = { r: "agent" | "enter" | "client"; u: string; d: string; s?: string; n?: string; e: number };
type Agent = { socket: WebSocket; userId: string; device?: Device; registering: boolean; authUntil: number; heardAt: number; jobs: Map<string, Job> };
type Device = {
  id: string;
  idScheme: number;
  userId: string;
  name: string;
  appVersion: string;
  enabled: boolean;
  primary: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  lanCertificate: string;
  workerLinked: boolean;
  lastSeenAt: number;
  agent?: Agent;
  waiters: Map<string, () => void>;
};
type Job = { id: string; agent: Agent; req: Request; res: Response; received: number; unacked: number; paused: boolean; done: boolean; timer?: ReturnType<typeof setTimeout> };

function fail(message: string, status: number) {
  return Object.assign(new Error(message), { status });
}

function bytesOf(data: Buffer | ArrayBuffer | Buffer[]) {
  return Array.isArray(data) ? Buffer.concat(data) : Buffer.isBuffer(data) ? data : Buffer.from(data);
}

export function createCloudRelay(identity: CloudIdentity, origin: string, ticketSecret = "") {
  const host = new URL(origin).host.toLowerCase();
  const ticketKey = /^[a-f0-9]{64}$/i.test(ticketSecret) ? Buffer.from(ticketSecret, "hex") : undefined;
  const ticketAad = Buffer.from("codaRelayTicket");
  const consumedEnters = new Map<string, number>();
  let routeCache: { value: RelayRoute; at: number } | undefined;
  const server = new WebSocketServer({ noServer: true, maxPayload: 1024 * 1024 });
  const agents = new Set<Agent>();
  const devices = new Map<string, Device>();
  const demotedPrimaryDevices = new Map<string, Set<string>>();
  const key = (userId: string, deviceId: string) => `${userId}\0${deviceId}`;

  function send(agent: Agent, frame: Record<string, unknown>) {
    if (agent.socket.readyState === 1) agent.socket.send(JSON.stringify(frame));
  }

  function sendBody(agent: Agent, id: string, payload: Uint8Array) {
    if (agent.socket.readyState !== 1) return;
    const idBytes = Buffer.from(id);
    agent.socket.send(Buffer.concat([Buffer.from([bodyFrame, idBytes.length]), idBytes, payload]), { binary: true });
  }

  function seal(ticket: Ticket) {
    if (!ticketKey) throw fail("服务器未配置 Worker 中继密钥，请联系管理员", 503);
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

  // 接力链路由 SSO 管理员设置，只对登录用户可读；读取失败时沿用上次结果，从未读到时按服务器原生链路。链路变化时通知所有电脑。
  async function route(accessToken: string): Promise<RelayRoute> {
    if (routeCache && Date.now() - routeCache.at < routeCacheMs) return routeCache.value;
    let value: RelayRoute;
    try {
      const response = await identity.fetchRequest(`${identity.ssoOrigin}/api/sso/account/relay`, {
        headers: { Authorization: `Bearer ${accessToken}`, Accept: "application/json" }, redirect: "error",
      });
      const body = await response.json() as { code?: number; data?: Partial<RelayRoute> };
      if (!response.ok || body.code !== 200) throw new Error("读取接力链路失败");
      const workerOrigin = typeof body.data?.workerOrigin === "string" && /^https:\/\/[^/?#]+$/.test(body.data.workerOrigin) ? body.data.workerOrigin : "";
      value = { mode: body.data?.mode === "worker" && workerOrigin ? "worker" : "server", workerOrigin };
    } catch {
      return routeCache?.value ?? { mode: "server", workerOrigin: "" };
    }
    const changed = routeCache && (routeCache.value.mode !== value.mode || routeCache.value.workerOrigin !== value.workerOrigin);
    routeCache = { value, at: Date.now() };
    if (changed) for (const agent of agents) if (agent.device) send(agent, { t: "route", route: value });
    return value;
  }

  function setPrimary(userId: string, primaryDeviceId: string, primary: boolean) {
    const demoted = demotedPrimaryDevices.get(userId);
    demoted?.delete(primaryDeviceId);
    if (!primary) return;
    for (const item of devices.values()) {
      if (item.userId === userId && item.id !== primaryDeviceId && item.primary) {
        item.primary = false;
        if (item.agent) {
          send(item.agent, { t: "primaryReplaced" });
        } else {
          let set = demotedPrimaryDevices.get(userId);
          if (!set) {
            set = new Set<string>();
            demotedPrimaryDevices.set(userId, set);
          }
          set.add(item.id);
        }
      }
    }
  }

  function resolveLanTls(frame: {
    lanTls?: z.infer<typeof lanTlsSchema>;
    lanCertificate?: string;
    lanAddresses?: string[];
  }): { lanCertificate: string; lanAddresses: string[] } | undefined {
    if (frame.lanTls) {
      return {
        lanCertificate: frame.lanTls.certificate.trim(),
        lanAddresses: frame.lanTls.addresses,
      };
    }
    if (frame.lanCertificate) {
      const httpsList = (frame.lanAddresses ?? []).filter(addr => httpsLanAddressSchema.safeParse(addr).success);
      return {
        lanCertificate: frame.lanCertificate.trim(),
        lanAddresses: httpsList,
      };
    }
    if (frame.lanAddresses !== undefined) {
      return {
        lanCertificate: "",
        lanAddresses: [],
      };
    }
    return undefined;
  }

  function view(device: Device) {
    const online = Boolean(device.agent);
    const hasLanTls = online && Boolean(device.lanCertificate);
    return {
      id: device.id,
      name: device.name,
      appVersion: device.appVersion,
      online,
      enabled: online && device.enabled,
      primary: device.primary,
      primaryDirectory: device.primaryDirectory,
      lanAddresses: hasLanTls ? device.lanAddresses : [],
      ...(hasLanTls ? { lanCertificate: device.lanCertificate } : {}),
      lastSeenAt: online ? Date.now() : device.lastSeenAt,
    };
  }

  function finish(job: Job) {
    if (job.done) return;
    job.done = true;
    clearTimeout(job.timer);
    job.agent.jobs.delete(job.id);
  }

  function abort(job: Job, status: number, message: string) {
    if (job.done) return;
    finish(job);
    send(job.agent, { t: "hcancel", id: job.id });
    if (job.res.headersSent) job.res.destroy();
    else job.res.status(status).set("Cache-Control", "no-store").json({ code: status, data: null, message });
  }

  function disconnect(agent: Agent) {
    for (const job of [...agent.jobs.values()]) abort(job, 502, "电脑连接已断开，请稍后再试");
    const device = agent.device;
    if (device?.agent !== agent) return;
    device.agent = undefined;
    device.lastSeenAt = Date.now();
  }

  function pruneLegacyUserDevices(userId: string) {
    const owned = [...devices.values()].filter(item => item.userId === userId);
    const hasUniqueIdDevice = owned.some(item => item.idScheme >= 2);
    if (!hasUniqueIdDevice) return;
    for (const item of owned) {
      if (!item.agent && item.idScheme < 2) {
        devices.delete(key(item.userId, item.id));
      }
    }
  }

  async function register(agent: Agent, frame: z.infer<typeof registerSchema>) {
    const session = await identity.authenticateBearer(frame.token, { requireIntrospect: true });
    const normalizedId = frame.deviceId.toLowerCase();
    const scheme = frame.idScheme ?? 1;
    let device = devices.get(key(session.userId, normalizedId));
    const demoted = demotedPrimaryDevices.get(session.userId);
    const primaryReplaced = frame.primary === true && Boolean(demoted?.has(normalizedId));
    if (primaryReplaced) demoted?.delete(normalizedId);
    const primary = frame.primary === true && !primaryReplaced;
    const resolvedLan = resolveLanTls(frame) ?? { lanCertificate: "", lanAddresses: [] };
    if (!device) {
      pruneLegacyUserDevices(session.userId);
      const owned = [...devices.values()].filter(item => item.userId === session.userId);
      if (owned.length >= maxDevicesPerUser) {
        const stale = owned.find(item => !item.agent);
        if (!stale) throw fail("同一账号同时在线的电脑已达到上限", 429);
        devices.delete(key(stale.userId, stale.id));
      }
      device = {
        id: normalizedId,
        idScheme: scheme,
        userId: session.userId,
        name: frame.name,
        appVersion: frame.appVersion,
        enabled: frame.enabled || primary,
        primary,
        primaryDirectory: frame.primaryDirectory ?? "",
        lanAddresses: resolvedLan.lanAddresses,
        lanCertificate: resolvedLan.lanCertificate,
        workerLinked: false,
        lastSeenAt: Date.now(),
        waiters: new Map(),
      };
      devices.set(key(session.userId, normalizedId), device);
    }
    if (frame.primary !== undefined && !primaryReplaced) {
      setPrimary(session.userId, normalizedId, primary);
    }
    // 同一台电脑重连时旧连接让位（关闭码 4000），之后的请求只走新连接。
    const previous = device.agent;
    if (previous && previous !== agent) {
      disconnect(previous);
      previous.socket.close(4000, "replaced");
    }
    Object.assign(device, {
      idScheme: scheme,
      name: frame.name,
      appVersion: frame.appVersion,
      enabled: frame.enabled || primary,
      ...(frame.primary !== undefined ? { primary } : {}),
      ...(frame.primaryDirectory !== undefined ? { primaryDirectory: frame.primaryDirectory } : {}),
      lanAddresses: resolvedLan.lanAddresses,
      lanCertificate: resolvedLan.lanCertificate,
      workerLinked: false,
      agent,
    });
    pruneLegacyUserDevices(session.userId);
    Object.assign(agent, { userId: session.userId, device, authUntil: Date.now() + authWindowMs });
    send(agent, { t: "registered", route: await route(frame.token) });
    if (primaryReplaced) send(agent, { t: "primaryReplaced" });
  }

  function reject(agent: Agent, error: unknown) {
    const status = (error as { status?: number })?.status ?? 500;
    send(agent, { t: "error", message: error instanceof Error ? error.message : "接力注册失败" });
    agent.socket.close(status === 401 || status === 403 ? 4401 : status === 429 ? 4429 : 4500, "rejected");
  }

  function onResponseHead(job: Job, frame: { status: number; headers: Record<string, string> }) {
    if (job.res.headersSent) return;
    clearTimeout(job.timer);
    job.res.status(frame.status);
    for (const [name, value] of Object.entries(frame.headers)) {
      const lower = name.toLowerCase();
      if (forwardResponseHeaders.has(lower) || lower.startsWith("x-coda-")) job.res.setHeader(lower, value);
    }
    // 先发响应头，流式响应（如 Agent 回复、事件流）立即在浏览器端开始。
    job.res.flushHeaders();
  }

  function onFrame(agent: Agent, data: Buffer, binary: boolean) {
    agent.heardAt = Date.now();
    if (binary) {
      if (!agent.device || data.length < 2 || data[0] !== chunkFrame) return;
      const idLength = data[1]!;
      const id = data.subarray(2, 2 + idLength).toString();
      const job = agent.jobs.get(id);
      // 已取消的请求仍可能收到在途数据，直接丢弃。
      if (!job || job.done) return;
      if (!job.res.headersSent) return abort(job, 502, "电脑返回的响应无效");
      const payload = data.subarray(2 + idLength);
      // 写入浏览器连接后再向桌面确认，桌面据此控制未确认字节，浏览器读得慢时桌面自然放慢。
      job.res.write(payload, () => send(agent, { t: "hack", id, n: payload.length }));
      return;
    }
    let raw: unknown;
    try { raw = JSON.parse(data.toString("utf8")); }
    catch { return agent.socket.close(4400, "invalid frame"); }
    if (!agent.device) {
      if (agent.registering) return;
      const parsed = registerSchema.safeParse(raw);
      if (!parsed.success) return agent.socket.close(4400, "register required");
      agent.registering = true;
      void register(agent, parsed.data).catch(error => reject(agent, error)).finally(() => { agent.registering = false; });
      return;
    }
    const parsed = frameSchema.safeParse(raw);
    if (!parsed.success) return;
    const frame = parsed.data;
    if (frame.t === "ping") return send(agent, { t: "pong" });
    if (frame.t === "auth") {
      void identity.authenticateBearer(frame.token, { requireIntrospect: true }).then(session => {
        if (session.userId !== agent.userId) throw fail("账号已变化", 401);
        agent.authUntil = Date.now() + authWindowMs;
        return route(frame.token).then(value => send(agent, { t: "route", route: value }));
      }).catch(error => {
        const status = (error as { status?: number })?.status;
        if (status === 401 || status === 403 || Date.now() >= agent.authUntil) reject(agent, error);
      });
      return;
    }
    if (frame.t === "ticket") {
      // 电脑连接 Worker 用的票据：只在这台电脑开启接力时签发，电脑每 4 分钟经这条已实时核验的连接换新。
      const device = agent.device;
      try {
        if (!device.enabled) throw fail("这台电脑没有开启接力", 409);
        send(agent, { t: "ticket", id: frame.id, ticket: seal({ r: "agent", u: agent.userId, d: device.id, e: Date.now() + ticketMs }) });
      } catch (error) { send(agent, { t: "ticket", id: frame.id, error: error instanceof Error ? error.message : "签发失败" }); }
      return;
    }
    if (frame.t === "state") {
      if (frame.primary !== undefined) {
        setPrimary(agent.userId, agent.device.id, frame.primary);
        agent.device.primary = frame.primary;
      }
      if (frame.primaryDirectory !== undefined) {
        agent.device.primaryDirectory = frame.primaryDirectory;
      }
      const nextLan = resolveLanTls(frame);
      if (nextLan !== undefined) {
        agent.device.lanCertificate = nextLan.lanCertificate;
        agent.device.lanAddresses = nextLan.lanAddresses;
      }
      agent.device.enabled = frame.enabled || agent.device.primary;
      agent.device.workerLinked = agent.device.enabled && frame.worker === true;
      if (frame.id) agent.device.waiters.get(frame.id)?.();
      return;
    }
    const job = agent.jobs.get(frame.id);
    if (!job || job.done) return;
    if (frame.t === "hres") return onResponseHead(job, frame);
    if (frame.t === "hend") {
      if (!job.res.headersSent) return abort(job, 502, "电脑返回的响应无效");
      finish(job);
      job.res.end();
      return;
    }
    if (frame.t === "herr") {
      finish(job);
      if (job.res.headersSent) job.res.destroy();
      else job.res.status(502).set("Cache-Control", "no-store").json({ code: 502, data: null, message: frame.message || "电脑处理请求失败，请重试" });
      return;
    }
    // 桌面已消费的上传字节：回到窗口一半以下时继续读取浏览器上传。
    job.unacked = Math.max(0, job.unacked - frame.n);
    if (job.paused && job.unacked <= windowBytes / 2) {
      job.paused = false;
      job.req.resume();
    }
  }

  function upgrade(req: IncomingMessage, socket: Duplex, head: Buffer) {
    const path = new URL(req.url ?? "/", "http://relay").pathname;
    if (path !== agentPath || req.headers.host?.toLowerCase() !== host) return void socket.destroy();
    server.handleUpgrade(req, socket, head, ws => {
      const agent: Agent = { socket: ws, userId: "", registering: false, authUntil: Date.now() + registerMs, heardAt: Date.now(), jobs: new Map() };
      agents.add(agent);
      ws.on("message", (data, binary) => onFrame(agent, bytesOf(data), binary));
      ws.on("close", () => {
        agents.delete(agent);
        disconnect(agent);
      });
      ws.on("error", () => ws.close());
    });
  }

  const sweep = setInterval(() => {
    const now = Date.now();
    for (const agent of agents) {
      if (now > agent.authUntil) agent.socket.close(4401, "auth expired");
      else if (now - agent.heardAt > silenceMs) agent.socket.close(4408, "silent");
    }
  }, 15_000);
  sweep.unref?.();

  function list(userId: string) {
    pruneLegacyUserDevices(userId);
    return [...devices.values()]
      .filter(device => device.userId === userId)
      .map(view)
      .sort((left, right) => Number(right.primary) - Number(left.primary) || Number(right.online) - Number(left.online) || right.lastSeenAt - left.lastSeenAt);
  }

  function isAvailable(userId: string, deviceId: string, mode: RelayRoute["mode"]) {
    const device = devices.get(key(userId, deviceId.toLowerCase()));
    return Boolean(device?.agent && device.enabled && (mode === "server" || device.workerLinked));
  }

  // 刚切换链路或刚开启接力时，电脑连上 Worker 需要几秒；进入前最多等 8 秒。
  async function waitAvailable(userId: string, deviceId: string, mode: RelayRoute["mode"]) {
    const normalizedId = deviceId.toLowerCase();
    for (let waited = 0; waited < 8000 && !isAvailable(userId, normalizedId, mode); waited += 500) {
      if (!devices.get(key(userId, normalizedId))?.agent) return false;
      await new Promise(resolve => setTimeout(resolve, 500));
    }
    return isAvailable(userId, normalizedId, mode);
  }

  // 浏览器进入 Worker 链路：60 秒内有效、只能使用一次的进入票据，由 Worker 立即经 renew 换成浏览器票据。
  function issueEnter(userId: string, deviceId: string, sessionId: string) {
    return seal({ r: "enter", u: userId, d: deviceId, s: sessionId, n: crypto.randomUUID(), e: Date.now() + enterMs });
  }

  // Worker 续签浏览器票据：每次都按工作台登录会话实时核验（含 introspect），登出或停用后立即失效；链路已切回服务器时拒绝。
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
    if ((await route(session.credentials.accessToken)).mode !== "worker") throw fail("接力链路已切换，请回到线上 Web 重新进入", 409);
    const expiresAt = now + ticketMs;
    return { ticket: seal({ r: "client", u: ticket.u, d: ticket.d, s: ticket.s, e: expiresAt }), expiresAt };
  }

  // 线上 Web 打开或关闭某台电脑的接力：转给桌面切换，等桌面回报新状态。
  function setEnabled(userId: string, deviceId: string, enabled: boolean) {
    const device = devices.get(key(userId, deviceId.toLowerCase()));
    const agent = device?.agent;
    if (!device || !agent) throw fail("这台电脑当前不在线，请确认电脑上的 Coda Bot 已打开并登录同一账号", 503);
    const id = crypto.randomUUID();
    return new Promise<ReturnType<typeof view>>((resolve, rejectRequest) => {
      const timer = setTimeout(() => {
        device.waiters.delete(id);
        rejectRequest(fail("电脑没有响应，请稍后再试", 504));
      }, configMs);
      device.waiters.set(id, () => {
        clearTimeout(timer);
        device.waiters.delete(id);
        resolve(view(device));
      });
      send(agent, { t: "config", id, enabled });
    });
  }

  // 浏览器请求进入中继：转给所选电脑，上传内容边读边转，响应边到边写回浏览器。
  function forward(userId: string, deviceId: string, req: Request, res: Response) {
    const device = devices.get(key(userId, deviceId.toLowerCase()));
    const agent = device?.agent;
    if (!device || !agent || !device.enabled) throw fail("这台电脑当前没有开启接力，请在“接力”里打开后再试", 503);
    if (agent.jobs.size >= maxRequestsPerDevice) throw fail("接力请求过多，请稍后再试", 503);
    const declared = Number(req.get("content-length") ?? 0);
    if (declared > maxBodyBytes) throw fail("上传内容超过接力上限 200 MB", 413);
    const headers: Record<string, string> = {};
    for (const [name, value] of Object.entries(req.headers)) {
      if (typeof value !== "string") continue;
      if (forwardRequestHeaders.has(name) || (name.startsWith("x-coda-") && name !== "x-coda-user" && name !== "x-coda-relay-device")) headers[name] = value;
    }
    const hasBody = !["GET", "HEAD"].includes(req.method) && (declared > 0 || req.get("transfer-encoding") !== undefined);
    const job: Job = { id: crypto.randomUUID(), agent, req, res, received: 0, unacked: 0, paused: false, done: false };
    agent.jobs.set(job.id, job);
    // 浏览器提前离开时通知桌面停止处理（如事件流、生成中的回复）。
    res.on("close", () => {
      if (job.done) return;
      finish(job);
      send(agent, { t: "hcancel", id: job.id });
    });
    const waitHead = () => {
      if (!job.done && !res.headersSent) job.timer = setTimeout(() => abort(job, 504, "电脑响应超时，请稍后再试"), headMs);
    };
    send(agent, { t: "hreq", id: job.id, method: req.method, url: req.originalUrl, headers, body: hasBody });
    if (!hasBody) return waitHead();
    req.on("data", (chunk: Buffer) => {
      if (job.done) return;
      job.received += chunk.length;
      if (job.received > maxBodyBytes) return abort(job, 413, "上传内容超过接力上限 200 MB");
      for (let offset = 0; offset < chunk.length; offset += chunkBytes) sendBody(agent, job.id, chunk.subarray(offset, offset + chunkBytes));
      job.unacked += chunk.length;
      if (job.unacked > windowBytes && !job.paused) {
        job.paused = true;
        req.pause();
      }
    });
    req.on("end", () => {
      if (job.done) return;
      send(agent, { t: "hreqend", id: job.id });
      waitHead();
    });
    req.on("error", () => abort(job, 400, "上传已中断"));
  }

  function attach(http: Server) {
    http.on("upgrade", upgrade);
  }

  function stop() {
    clearInterval(sweep);
    for (const agent of agents) agent.socket.close(1001, "shutdown");
  }

  return { attach, list, route, isAvailable, waitAvailable, issueEnter, renew, setEnabled, forward, stop };
}

export type CloudRelay = ReturnType<typeof createCloudRelay>;
