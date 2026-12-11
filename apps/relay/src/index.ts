import { authenticate } from "./token";
import { decoder, encoder, errorResponse, fail, fromBase64Url, RelayError, safeMethods, unavailableMessage, uuidPattern, type Env } from "./shared";
export { RelayAccount } from "./relayAccount";

// 跨端接力中继服务：只依赖 SSO，与线上 Web 互不依赖。电脑带 SSO 工作台访问令牌连上所属账号的 Durable Object 并保持；
// App（安卓或另一台电脑）带同一账号的令牌与 x-coda-relay-device 访问任意路径，请求按帧转给所选电脑，响应边到边回传。
// 浏览器接力是线上 Web 的可选入口：Web 在线时签发一次性进入票据并负责续签（实时核验工作台会话），Web 下线时只有浏览器入口不可用。

const desktopClient = ["codaDesktop"] as const;
const accountClients = ["codaDesktop", "codaWorkbench"] as const;
const cookieName = "__Host-codaRelay";
const ticketAad = encoder.encode("codaRelayTicket");
const maxControlBodyBytes = 8 * 1024;

type Ticket = { r: "enter" | "client"; u: string; d: string; e: number };

function account(env: Env, sub: string) {
  return env.RELAY.get(env.RELAY.idFromName(sub));
}

// 转给账号实例的请求：清掉客户端自带的内部头，只写入入口核验得到的账号与目标电脑。
function internal(source: Request, url: string, op: string, sub: string, extra: Record<string, string> = {}) {
  const request = new Request(url, source);
  for (const name of [...request.headers.keys()]) if (name.startsWith("x-relay-")) request.headers.delete(name);
  request.headers.delete("authorization");
  request.headers.delete("cookie");
  request.headers.set("x-relay-op", op);
  request.headers.set("x-relay-sub", sub);
  for (const [name, value] of Object.entries(extra)) request.headers.set(name, value);
  return request;
}

// Bearer 请求不得带 Cookie，也不接受跨站页面发起；写请求的来源必须是本服务。
function assertBearerRequest(request: Request, url: URL, write: boolean) {
  if (request.headers.has("cookie") || request.headers.get("sec-fetch-site") === "cross-site") return fail(401, "客户端登录凭据无效");
  if (write && request.headers.get("origin") !== url.origin) return fail(403, "请求来源无效");
  return undefined;
}

// 控制接口在鉴权前读请求体：边读边计数，超过 8 KiB 立即放弃，不把分块上传的大请求体整包读进内存。
async function readControlBody(request: Request) {
  if (Number(request.headers.get("content-length") ?? 0) > maxControlBodyBytes || !request.body) return undefined;
  const reader = request.body.getReader();
  const bytes = new Uint8Array(maxControlBodyBytes);
  let size = 0;
  try {
    for (let chunk = await reader.read(); !chunk.done; chunk = await reader.read()) {
      if (size + chunk.value.byteLength > maxControlBodyBytes) {
        await reader.cancel().catch(() => {});
        return undefined;
      }
      bytes.set(chunk.value, size);
      size += chunk.value.byteLength;
    }
  } catch { return undefined; }
  try { return JSON.parse(decoder.decode(bytes.subarray(0, size))) as Record<string, unknown>; } catch { return undefined; }
}

// 电脑连接：升级请求带工作台访问令牌，本地验签并经 SSO 实时核验后交给该账号的实例。
// 核验失败也先完成升级，再发错误帧并以关闭码告知原因：4401 为凭据被拒绝（电脑停止重试直到账号变化），4503 为暂时不可用。
async function agentConnect(request: Request, env: Env) {
  if (request.headers.get("upgrade")?.toLowerCase() !== "websocket") return fail(426, "需要 WebSocket 连接");
  let sub: string;
  let tenant: string;
  try {
    ({ identity: { sub, tenant } } = await authenticate(env, request, desktopClient, true));
  } catch (error) {
    const status = error instanceof RelayError ? error.status : 503;
    const [client, server] = Object.values(new WebSocketPair()) as [WebSocket, WebSocket];
    server.accept();
    server.send(JSON.stringify({ t: "error", message: status >= 500 || !(error instanceof Error) ? unavailableMessage : error.message }));
    server.close(status === 401 || status === 403 ? 4401 : 4503, "rejected");
    return new Response(null, { status: 101, webSocket: client });
  }
  return account(env, sub).fetch(internal(request, "https://account/agent", "agent", sub, { "x-relay-tenant": tenant }));
}

// 设备列表、开关与客户端登记：桌面与线上 Web 都可以代表同一账号调用；只读接口本地验签，写接口实时核验。
async function control(request: Request, env: Env, url: URL) {
  const write = request.method === "POST";
  const rejected = assertBearerRequest(request, url, write);
  if (rejected) return rejected;
  if (url.pathname === "/__relay/devices") {
    if (request.method !== "GET") return fail(405, "请求方法无效");
    const { identity } = await authenticate(env, request, accountClients, false);
    return account(env, identity.sub).fetch(internal(request, "https://account/devices", "devices", identity.sub));
  }
  if (!write) return fail(405, "请求方法无效");
  const body = await readControlBody(request);
  if (!body) return fail(400, "请求内容无效");
  if (url.pathname === "/__relay/toggle") {
    const { identity } = await authenticate(env, request, accountClients, true);
    if (typeof body.deviceId !== "string" || !uuidPattern.test(body.deviceId) || typeof body.enabled !== "boolean") return fail(400, "请选择有效的电脑");
    return account(env, identity.sub).fetch(internal(new Request(request.url, { method: "POST" }), "https://account/toggle", "toggle", identity.sub, {
      "x-relay-device": body.deviceId.toLowerCase(),
      "x-relay-enabled": body.enabled ? "1" : "0",
    }));
  }
  if (url.pathname === "/__relay/client") {
    const { identity } = await authenticate(env, request, desktopClient, true);
    return account(env, identity.sub).fetch(internal(new Request(request.url, { method: "POST", body: JSON.stringify(body) }), "https://account/client", "client", identity.sub));
  }
  return fail(404, "接口不存在");
}

// 页面脚本与样式文件名带内容哈希，按“账号 + 电脑 + 路径”缓存在 Cloudflare 节点，不同账号之间不共享。
async function forward(request: Request, env: Env, ctx: ExecutionContext, url: URL, sub: string, deviceId: string) {
  const cacheKey = request.method === "GET" && url.pathname.startsWith("/assets/")
    ? new Request(`${url.origin}/__relayCache/${sub}/${deviceId}${url.pathname}`) : undefined;
  const cached = cacheKey ? await caches.default.match(cacheKey) : undefined;
  if (cached) return cached;
  const response = await account(env, sub).fetch(internal(request, `https://account${url.pathname}${url.search}`, "forward", sub, { "x-relay-device": deviceId }));
  if (cacheKey && response.status === 200 && /immutable/.test(response.headers.get("cache-control") ?? "")) {
    ctx.waitUntil(caches.default.put(cacheKey, response.clone()));
  }
  return response;
}

// App 数据通道：Bearer 令牌 + x-coda-relay-device，任意路径转给同一账号的所选电脑；读请求本地验签，写请求实时核验。
async function appChannel(request: Request, env: Env, ctx: ExecutionContext, url: URL, deviceId: string) {
  if (!uuidPattern.test(deviceId)) return fail(400, "接力设备无效");
  const write = !safeMethods.has(request.method);
  const rejected = assertBearerRequest(request, url, write);
  if (rejected) return rejected;
  const { identity } = await authenticate(env, request, desktopClient, write);
  return forward(request, env, ctx, url, identity.sub, deviceId.toLowerCase());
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

// 浏览器票据格式 v1.<iv>.<密文+认证标签>，与线上 Web 的 AES-256-GCM 密封一致。
async function openTicket(env: Env, raw: string): Promise<Ticket | null> {
  const [version, iv, body, extra] = raw.split(".");
  if (version !== "v1" || !iv || !body || extra !== undefined) return null;
  try {
    const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: fromBase64Url(iv), additionalData: ticketAad }, await ticketKey(env), fromBase64Url(body));
    const ticket = JSON.parse(decoder.decode(plain)) as Partial<Ticket>;
    return typeof ticket.u === "string" && uuidPattern.test(ticket.u) && typeof ticket.d === "string" && uuidPattern.test(ticket.d)
      && typeof ticket.e === "number" && (ticket.r === "enter" || ticket.r === "client")
      ? { r: ticket.r, u: ticket.u.toLowerCase(), d: ticket.d.toLowerCase(), e: ticket.e } : null;
  } catch { return null; }
}

// 浏览器票据的换取与续签都回到线上 Web：每次实时核验工作台登录会话；Web 下线时浏览器入口不可用。
async function renew(env: Env, raw: string): Promise<{ ticket: string } | { status: number; message: string }> {
  let response: Response;
  try {
    response = await fetch(`${env.WORKBENCH_ORIGIN}/api/cloud/relay/renew`, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json", origin: env.WORKBENCH_ORIGIN },
      body: JSON.stringify({ ticket: raw }),
      redirect: "manual",
      signal: AbortSignal.timeout(10_000),
    });
  } catch { return { status: 503, message: "服务暂时不可用，请稍后再试" }; }
  const body = await response.json().catch(() => null) as { code?: number; data?: { ticket?: unknown }; message?: string } | null;
  if (response.ok && body?.code === 200 && typeof body.data?.ticket === "string") return { ticket: body.data.ticket };
  return { status: response.status >= 500 || response.status < 400 ? 503 : response.status === 409 ? 409 : 401, message: body?.message || "接力已失效，请回到线上 Web 重新进入" };
}

function readCookie(request: Request) {
  return (request.headers.get("cookie") ?? "").split(";").map(item => item.trim()).find(item => item.startsWith(`${cookieName}=`))?.slice(cookieName.length + 1);
}

const ticketCookie = (ticket: string) => `${cookieName}=${ticket}; Path=/; Secure; HttpOnly; SameSite=Lax`;

// 回到线上 Web：清除接力 Cookie，用户在“接力”里重新进入。
function backToWeb(env: Env) {
  return new Response(null, { status: 302, headers: { location: `${env.WORKBENCH_ORIGIN}/`, "set-cookie": `${cookieName}=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax`, "cache-control": "no-store" } });
}

// 浏览器进入：一次性进入票据经线上 Web 换成浏览器票据，写入本域 Cookie 后打开接力页面。
async function enter(url: URL, env: Env) {
  const raw = url.searchParams.get("t") ?? "";
  const hash = url.searchParams.get("target") === "coda" ? "#/coda" : "#/home";
  const result = raw ? await renew(env, raw) : null;
  if (!result || !("ticket" in result)) return backToWeb(env);
  return new Response(null, { status: 302, headers: { location: `/?relay=1${hash}`, "set-cookie": ticketCookie(result.ticket), "cache-control": "no-store" } });
}

async function browser(request: Request, env: Env, ctx: ExecutionContext, url: URL) {
  const page = request.method === "GET" && url.pathname === "/";
  const raw = readCookie(request);
  const ticket = raw ? await openTicket(env, raw) : null;
  if (!raw || !ticket || ticket.r !== "client") return page ? backToWeb(env) : fail(401, "请先在线上 Web 的“接力”里进入");
  if (page && url.searchParams.get("relay") !== "1") {
    return new Response(null, { status: 302, headers: { location: "/?relay=1", "cache-control": "no-store" } });
  }
  const write = !safeMethods.has(request.method);
  if (request.headers.get("sec-fetch-site") === "cross-site" || (write && request.headers.get("origin") !== url.origin)) return fail(403, "页面来源无效");
  const expectedUser = request.headers.get("x-coda-user");
  if (expectedUser !== ticket.u && (expectedUser !== null || write)) {
    return fail(409, "页面登录身份已变化，请刷新后再操作", { "x-coda-identity": "mismatch" });
  }
  // 写请求每次回线上 Web 实时核验；读请求在票据 5 分钟有效期内只在这里校验，过期后续签。
  let renewedCookie: string | undefined;
  if (write || ticket.e <= Date.now()) {
    const result = await renew(env, raw);
    if (!("ticket" in result)) return page ? backToWeb(env) : fail(result.status, result.message);
    renewedCookie = ticketCookie(result.ticket);
  }
  const response = await forward(request, env, ctx, url, ticket.u, ticket.d);
  if (page && response.headers.has("x-relay-offline")) return backToWeb(env);
  if (!renewedCookie) return response;
  const withCookie = new Response(response.body, response);
  withCookie.headers.append("set-cookie", renewedCookie);
  return withCookie;
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    try {
      if (url.pathname === "/__relay/agent") return await agentConnect(request, env);
      if (url.pathname === "/__relay/enter") return await enter(url, env);
      if (url.pathname.startsWith("/__relay/")) return await control(request, env, url);
      if (url.pathname === "/api/cloud/relay/exit") return backToWeb(env);
      const deviceId = request.headers.get("x-coda-relay-device");
      if (deviceId !== null) return await appChannel(request, env, ctx, url, deviceId);
      return await browser(request, env, ctx, url);
    } catch (error) {
      if (!(error instanceof RelayError)) {
        console.error(JSON.stringify({ message: "relay fetch failed", path: url.pathname, error: error instanceof Error ? error.message : String(error) }));
      }
      return errorResponse(error);
    }
  },
} satisfies ExportedHandler<Env>;
