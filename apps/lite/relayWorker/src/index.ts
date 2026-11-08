import { DurableObject } from "cloudflare:workers";

// 跨端接力的 Cloudflare Workers 中继：管理员在 SSO 后台把“跨端接力链路”切到 Worker 时使用，否则走 Web 工作台的服务器原生中继。
// 电脑凭 Web 工作台签发的票据连上按“用户 + 电脑”划分的 Durable Object（默认建在离电脑最近的机房）；浏览器带同一账号的票据 Cookie
// 访问时，页面与接口请求按 apps/lite/server/src/utils/cloud/relay.ts 的同一套帧协议多路复用转给电脑，响应边到边回传。
// 只在内存中转发，不保存任何工程内容。票据的签发与续签都在 Web 工作台完成（工作台会话实时核验），这里只解密校验有效期与归属。

interface Env {
  RELAY: DurableObjectNamespace<RelayTunnel>;
  WORKBENCH_ORIGIN: string;
  RELAY_TICKET_SECRET: string;
}
type Ticket = { r: "agent" | "enter" | "client"; u: string; d: string; s?: string; e: number };
type Attachment = { user: string; device: string; authUntil: number; heardAt: number };
type Job = {
  id: string; ws: WebSocket; done: boolean; pendingAck: number; unacked: number;
  resolve?: (response: Response) => void; controller?: ReadableStreamDefaultController<Uint8Array>;
  wake?: () => void; timer?: ReturnType<typeof setTimeout>;
};

const cookieName = "__Host-codaRelay";
const headMs = 120_000;
const chunkBytes = 256 * 1024;
// 每个请求最多 4 MiB 未确认：电脑读上传慢时暂停读取浏览器上传；浏览器读响应慢时延迟向电脑确认，电脑随之放慢。
const windowBytes = 4 * 1024 * 1024;
// Cloudflare 单次请求体上限 100 MB。
const maxBodyBytes = 100 * 1024 * 1024;
const maxJobs = 256;
const silenceMs = 90_000;
const chunkFrame = 1;
const bodyFrame = 2;
const nullBodyStatuses = new Set([101, 204, 205, 304]);
// 转给电脑的请求头与回给浏览器的响应头，与服务器原生中继一致；不转发 Cookie，电脑核对来源后改写为本机地址。
const forwardRequestHeaders = new Set(["accept", "accept-language", "content-type", "content-length", "range", "if-none-match", "if-modified-since", "origin", "referer"]);
const forwardResponseHeaders = new Set(["content-type", "content-range", "accept-ranges", "content-disposition", "cache-control", "etag", "last-modified", "location", "x-content-type-options", "content-security-policy"]);
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const ticketAad = encoder.encode("codaRelayTicket");

function json(status: number, message: string, headers: Record<string, string> = {}) {
  return Response.json({ code: status, data: null, message }, { status, headers: { "cache-control": "no-store", ...headers } });
}

function fromBase64Url(value: string) {
  return Uint8Array.from(atob(value.replaceAll("-", "+").replaceAll("_", "/")), char => char.charCodeAt(0));
}

let keyCache: { secret: string; key: Promise<CryptoKey> } | undefined;
function ticketKey(env: Env) {
  if (!/^[a-f0-9]{64}$/i.test(env.RELAY_TICKET_SECRET ?? "")) throw new Error("RELAY_TICKET_SECRET 未配置");
  if (keyCache?.secret !== env.RELAY_TICKET_SECRET) {
    const bytes = new Uint8Array(env.RELAY_TICKET_SECRET.match(/../g)!.map(pair => Number.parseInt(pair, 16)));
    keyCache = { secret: env.RELAY_TICKET_SECRET, key: crypto.subtle.importKey("raw", bytes, "AES-GCM", false, ["decrypt"]) };
  }
  return keyCache.key;
}

// 票据格式 v1.<iv>.<密文+认证标签>，与 Web 工作台的 AES-256-GCM 密封一致。
async function openTicket(env: Env, raw: string): Promise<Ticket | null> {
  const [version, iv, body, extra] = raw.split(".");
  if (version !== "v1" || !iv || !body || extra !== undefined) return null;
  try {
    const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: fromBase64Url(iv), additionalData: ticketAad }, await ticketKey(env), fromBase64Url(body));
    const ticket = JSON.parse(decoder.decode(plain)) as Partial<Ticket>;
    return typeof ticket.u === "string" && typeof ticket.d === "string" && typeof ticket.e === "number" && ["agent", "enter", "client"].includes(ticket.r ?? "")
      ? ticket as Ticket : null;
  } catch { return null; }
}

// 浏览器票据的换取与续签都回到 Web 工作台：每次实时核验工作台登录会话，会话失效或链路已切回服务器时拒绝。
async function renew(env: Env, raw: string): Promise<{ ticket: string } | { status: number; message: string }> {
  let response: Response;
  try {
    response = await fetch(`${env.WORKBENCH_ORIGIN}/api/cloud/relay/renew`, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json", origin: env.WORKBENCH_ORIGIN },
      body: JSON.stringify({ ticket: raw }),
      redirect: "manual",
    });
  } catch { return { status: 503, message: "服务暂时不可用，请稍后再试" }; }
  const body = await response.json().catch(() => null) as { code?: number; data?: { ticket?: unknown }; message?: string } | null;
  if (response.ok && body?.code === 200 && typeof body.data?.ticket === "string") return { ticket: body.data.ticket };
  return { status: response.status >= 500 ? 503 : response.status === 409 ? 409 : 401, message: body?.message || "接力已失效，请回到线上 Web 重新进入" };
}

function readCookie(request: Request) {
  return (request.headers.get("cookie") ?? "").split(";").map(item => item.trim()).find(item => item.startsWith(`${cookieName}=`))?.slice(cookieName.length + 1);
}

const ticketCookie = (ticket: string) => `${cookieName}=${ticket}; Path=/; Secure; HttpOnly; SameSite=Lax`;

// 回到线上 Web：清除接力 Cookie，用户在“接力”里重新进入。
function backToWeb(env: Env) {
  return new Response(null, { status: 302, headers: { location: `${env.WORKBENCH_ORIGIN}/`, "set-cookie": `${cookieName}=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax`, "cache-control": "no-store" } });
}

function tunnel(env: Env, ticket: Ticket) {
  return env.RELAY.get(env.RELAY.idFromName(`${ticket.u}:${ticket.d}`));
}

// 电脑连接：票据在升级请求的 Authorization 头里，校验后按票据里的用户与电脑交给对应实例。
async function agentConnect(request: Request, env: Env) {
  if (request.headers.get("upgrade")?.toLowerCase() !== "websocket") return json(426, "需要 WebSocket 连接");
  const raw = /^Bearer (\S+)$/.exec(request.headers.get("authorization") ?? "")?.[1];
  const ticket = raw ? await openTicket(env, raw) : null;
  if (!ticket || ticket.r !== "agent" || ticket.e <= Date.now()) return json(401, "接力凭据无效");
  const forwarded = new Request("https://tunnel/agent", request);
  forwarded.headers.delete("authorization");
  forwarded.headers.set("x-relay-role", "agent");
  forwarded.headers.set("x-relay-user", ticket.u);
  forwarded.headers.set("x-relay-device", ticket.d);
  forwarded.headers.set("x-relay-expires", String(ticket.e));
  return tunnel(env, ticket).fetch(forwarded);
}

// 浏览器进入：一次性进入票据经 Web 工作台换成浏览器票据，写入本域 Cookie 后打开接力页面。
async function enter(url: URL, env: Env) {
  const raw = url.searchParams.get("t") ?? "";
  const hash = url.searchParams.get("target") === "coda" ? "#/coda" : "#/home";
  const result = raw ? await renew(env, raw) : null;
  if (!result || !("ticket" in result)) return backToWeb(env);
  return new Response(null, { status: 302, headers: { location: `/?relay=1${hash}`, "set-cookie": ticketCookie(result.ticket), "cache-control": "no-store" } });
}

async function client(request: Request, env: Env, ctx: ExecutionContext, url: URL) {
  const page = request.method === "GET" && url.pathname === "/";
  const raw = readCookie(request);
  const ticket = raw ? await openTicket(env, raw) : null;
  if (!raw || !ticket || ticket.r !== "client") return page ? backToWeb(env) : json(401, "请先在线上 Web 的“接力”里进入");
  if (page && url.searchParams.get("relay") !== "1") {
    return new Response(null, { status: 302, headers: { location: "/?relay=1", "cache-control": "no-store" } });
  }
  const write = !["GET", "HEAD", "OPTIONS"].includes(request.method);
  if (request.headers.get("sec-fetch-site") === "cross-site" || (write && request.headers.get("origin") !== url.origin)) return json(403, "页面来源无效");
  const expectedUser = request.headers.get("x-coda-user");
  if (expectedUser !== ticket.u && (expectedUser !== null || write)) {
    return json(409, "页面登录身份已变化，请刷新后再操作", { "x-coda-identity": "mismatch" });
  }
  // 写请求每次回 Web 工作台实时核验；读请求在票据 5 分钟有效期内只在这里校验，过期后续签。
  let renewedCookie: string | undefined;
  if (write || ticket.e <= Date.now()) {
    const result = await renew(env, raw);
    if (!("ticket" in result)) return page ? backToWeb(env) : json(result.status, result.message);
    renewedCookie = ticketCookie(result.ticket);
  }
  // 页面脚本与样式文件名带内容哈希，按“用户 + 电脑 + 路径”缓存在 Cloudflare 节点，不同用户之间不共享。
  const cacheKey = request.method === "GET" && url.pathname.startsWith("/assets/")
    ? new Request(`${url.origin}/__relayCache/${ticket.u}/${ticket.d}${url.pathname}`) : undefined;
  let response = cacheKey ? await caches.default.match(cacheKey) : undefined;
  if (!response) {
    const forwarded = new Request(`https://tunnel${url.pathname}${url.search}`, request);
    forwarded.headers.delete("cookie");
    forwarded.headers.set("x-relay-role", "client");
    response = await tunnel(env, ticket).fetch(forwarded);
    if (page && response.headers.has("x-relay-offline")) return backToWeb(env);
    if (cacheKey && response.status === 200 && /immutable/.test(response.headers.get("cache-control") ?? "")) {
      ctx.waitUntil(caches.default.put(cacheKey, response.clone()));
    }
  }
  if (!renewedCookie) return response;
  const withCookie = new Response(response.body, response);
  withCookie.headers.append("set-cookie", renewedCookie);
  return withCookie;
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname === "/__relay/agent") return agentConnect(request, env);
    if (url.pathname === "/__relay/enter") return enter(url, env);
    if (url.pathname === "/api/cloud/relay/exit") return backToWeb(env);
    return client(request, env, ctx, url);
  },
} satisfies ExportedHandler<Env>;

function binaryFrame(kind: number, id: string, payload: Uint8Array) {
  const idBytes = encoder.encode(id);
  const frame = new Uint8Array(2 + idBytes.length + payload.byteLength);
  frame.set([kind, idBytes.length]);
  frame.set(idBytes, 2);
  frame.set(payload, 2 + idBytes.length);
  return frame;
}

function trySend(ws: WebSocket, data: string | Uint8Array) {
  try { ws.send(data); } catch { /* 连接已断开，由关闭事件统一结束请求 */ }
}

// 一个实例对应一个用户的一台电脑：保持电脑的 WebSocket（休眠时不计时长，心跳由运行时直接应答），转发该电脑的全部接力请求。
export class RelayTunnel extends DurableObject<Env> {
  private jobs = new Map<string, Job>();

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('{"t":"ping"}', '{"t":"pong"}'));
  }

  async fetch(request: Request) {
    return request.headers.get("x-relay-role") === "agent" ? this.accept(request) : this.forward(request);
  }

  // 同一台电脑重连时旧连接让位（关闭码 4000），之后的请求只走新连接。
  private accept(request: Request) {
    for (const old of this.ctx.getWebSockets()) {
      this.dropJobs(old);
      try { old.close(4000, "replaced"); } catch { /* 已关闭 */ }
    }
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server);
    server.serializeAttachment({
      user: request.headers.get("x-relay-user") ?? "",
      device: request.headers.get("x-relay-device") ?? "",
      authUntil: Number(request.headers.get("x-relay-expires") ?? 0),
      heardAt: Date.now(),
    } satisfies Attachment);
    return new Response(null, { status: 101, webSocket: client });
  }

  // 票据过期或 90 秒内没有心跳的连接视为失效并关闭。
  private liveAgent() {
    const now = Date.now();
    for (const ws of this.ctx.getWebSockets()) {
      if (ws.readyState !== WebSocket.READY_STATE_OPEN) continue;
      const attachment = ws.deserializeAttachment() as Attachment;
      const heardAt = Math.max(attachment.heardAt, this.ctx.getWebSocketAutoResponseTimestamp(ws)?.getTime() ?? 0);
      if (attachment.authUntil > now && now - heardAt < silenceMs) return ws;
      try { ws.close(attachment.authUntil <= now ? 4401 : 4408, "expired"); } catch { /* 已关闭 */ }
    }
    return null;
  }

  private forward(request: Request) {
    const ws = this.liveAgent();
    if (!ws) return json(503, "这台电脑当前没有连接接力，请确认电脑上的 Coda Bot 已打开并开启接力", { "x-relay-offline": "1" });
    if (this.jobs.size >= maxJobs) return json(503, "接力请求过多，请稍后再试");
    if (Number(request.headers.get("content-length") ?? 0) > maxBodyBytes) return json(413, "上传内容超过接力上限 100 MB");
    const url = new URL(request.url);
    const headers: Record<string, string> = {};
    request.headers.forEach((value, name) => {
      if (forwardRequestHeaders.has(name) || (name.startsWith("x-coda-") && name !== "x-coda-user")) headers[name] = value;
    });
    const hasBody = Boolean(request.body) && !["GET", "HEAD"].includes(request.method);
    return new Promise<Response>(resolve => {
      const job: Job = { id: crypto.randomUUID(), ws, done: false, pendingAck: 0, unacked: 0, resolve };
      this.jobs.set(job.id, job);
      // 浏览器离开时通知电脑停止处理（如事件流、生成中的回复）。
      request.signal.addEventListener("abort", () => this.cancel(job));
      trySend(ws, JSON.stringify({ t: "hreq", id: job.id, method: request.method, url: `${url.pathname}${url.search}`, headers, body: hasBody }));
      if (hasBody) void this.pump(job, request.body!);
      else this.waitHead(job);
    });
  }

  private waitHead(job: Job) {
    if (!job.done && job.resolve) job.timer = setTimeout(() => this.fail(job, 504, "电脑响应超时，请稍后再试"), headMs);
  }

  // 上传内容按 256 KiB 分块转给电脑，未确认超过 4 MiB 时等电脑确认再继续。
  private async pump(job: Job, body: ReadableStream<Uint8Array>) {
    const reader = body.getReader();
    try {
      for (;;) {
        const step = await reader.read();
        if (step.done || job.done) break;
        for (let offset = 0; offset < step.value.byteLength; offset += chunkBytes) {
          while (job.unacked > windowBytes && !job.done) await new Promise<void>(wake => { job.wake = wake; });
          if (job.done) return;
          const piece = step.value.subarray(offset, offset + chunkBytes);
          trySend(job.ws, binaryFrame(bodyFrame, job.id, piece));
          job.unacked += piece.byteLength;
        }
      }
      if (job.done) return;
      trySend(job.ws, JSON.stringify({ t: "hreqend", id: job.id }));
      this.waitHead(job);
    } catch {
      this.fail(job, 400, "上传已中断");
    } finally {
      if (job.done) await reader.cancel().catch(() => {});
    }
  }

  async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
    if (typeof message !== "string") return this.onChunk(new Uint8Array(message));
    let frame: Record<string, unknown>;
    try { frame = JSON.parse(message) as Record<string, unknown>; }
    catch { return ws.close(4400, "invalid frame"); }
    if (frame.t === "auth" && typeof frame.ticket === "string") return this.reauth(ws, frame.ticket);
    const job = typeof frame.id === "string" ? this.jobs.get(frame.id) : undefined;
    if (!job || job.done) return;
    if (frame.t === "hres") return this.onHead(job, frame);
    if (frame.t === "hend") {
      if (job.resolve) return this.fail(job, 502, "电脑返回的响应无效");
      job.controller?.close();
      return this.finish(job);
    }
    if (frame.t === "herr") return this.fail(job, 502, typeof frame.message === "string" && frame.message ? frame.message.slice(0, 200) : "电脑处理请求失败，请重试");
    if (frame.t === "hack" && typeof frame.n === "number") {
      job.unacked = Math.max(0, job.unacked - frame.n);
      job.wake?.();
    }
  }

  async webSocketClose(ws: WebSocket) {
    this.dropJobs(ws);
  }

  async webSocketError(ws: WebSocket) {
    this.dropJobs(ws);
  }

  // 电脑每 4 分钟换新票据：必须是同一用户与电脑的电脑票据，否则断开。
  private async reauth(ws: WebSocket, raw: string) {
    const attachment = ws.deserializeAttachment() as Attachment;
    const ticket = await openTicket(this.env, raw);
    if (!ticket || ticket.r !== "agent" || ticket.u !== attachment.user || ticket.d !== attachment.device || ticket.e <= Date.now()) {
      return ws.close(4401, "auth failed");
    }
    ws.serializeAttachment({ ...attachment, authUntil: ticket.e, heardAt: Date.now() } satisfies Attachment);
  }

  private onHead(job: Job, frame: Record<string, unknown>) {
    const resolve = job.resolve;
    if (!resolve) return;
    job.resolve = undefined;
    if (job.timer !== undefined) clearTimeout(job.timer);
    const status = typeof frame.status === "number" && frame.status >= 200 && frame.status <= 599 ? frame.status : 502;
    const headers = new Headers();
    for (const [name, value] of Object.entries((frame.headers ?? {}) as Record<string, unknown>)) {
      const lower = name.toLowerCase();
      if (typeof value === "string" && (forwardResponseHeaders.has(lower) || lower.startsWith("x-coda-"))) headers.set(lower, value);
    }
    if (nullBodyStatuses.has(status)) return resolve(new Response(null, { status, headers }));
    const stream = new ReadableStream<Uint8Array>({
      start: controller => { job.controller = controller; },
      pull: () => this.flushAck(job),
      cancel: () => this.cancel(job),
    }, { highWaterMark: windowBytes / 2, size: chunk => chunk.byteLength });
    resolve(new Response(stream, { status, headers }));
  }

  private onChunk(bytes: Uint8Array) {
    if (bytes.length < 2 || bytes[0] !== chunkFrame) return;
    const idLength = bytes[1]!;
    const job = this.jobs.get(decoder.decode(bytes.subarray(2, 2 + idLength)));
    // 已取消的请求仍可能收到在途数据，直接丢弃。
    if (!job || job.done || !job.controller) return;
    const payload = bytes.slice(2 + idLength);
    job.controller.enqueue(payload);
    job.pendingAck += payload.byteLength;
    if ((job.controller.desiredSize ?? 0) > 0) this.flushAck(job);
  }

  // 浏览器读走数据后再向电脑确认，浏览器读得慢时电脑自然放慢。
  private flushAck(job: Job) {
    if (job.done || !job.pendingAck) return;
    trySend(job.ws, JSON.stringify({ t: "hack", id: job.id, n: job.pendingAck }));
    job.pendingAck = 0;
  }

  private finish(job: Job) {
    if (job.done) return;
    job.done = true;
    if (job.timer !== undefined) clearTimeout(job.timer);
    this.jobs.delete(job.id);
    job.wake?.();
  }

  private cancel(job: Job) {
    if (job.done) return;
    trySend(job.ws, JSON.stringify({ t: "hcancel", id: job.id }));
    this.finish(job);
  }

  private fail(job: Job, status: number, message: string) {
    if (job.done) return;
    trySend(job.ws, JSON.stringify({ t: "hcancel", id: job.id }));
    if (job.resolve) job.resolve(json(status, message));
    else job.controller?.error(new Error(message));
    this.finish(job);
  }

  private dropJobs(ws: WebSocket) {
    for (const job of [...this.jobs.values()]) if (job.ws === ws) this.fail(job, 502, "电脑连接已断开，请稍后再试");
  }
}
