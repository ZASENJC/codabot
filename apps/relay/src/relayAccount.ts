import { DurableObject } from "cloudflare:workers";
import { liveCheck, verifyToken } from "./token";
import { decoder, encoder, fail, json, RelayError, uuidPattern, type Env, type Tenant } from "./shared";

// 一个账号一个实例：用休眠 WebSocket 保管该账号所有电脑的连接，用实例存储保存设备与客户端元数据，并转发该账号的全部接力请求。
// 账号只取自入口已核验的令牌（实例按 SSO 用户 ID 命名），从不取自客户端输入；工程内容只在内存中按帧转发，不落盘。
// 帧协议参照 yetone/alma-relay（MIT）的 protocol 2：JSON 控制帧，加二进制数据帧 [kind:u8][idLen:u8][id][payload]。

type Attachment = { sub: string; tenant: Tenant; device?: string; openedAt: number; authUntil: number; heardAt: number };
type DeviceRecord = {
  id: string;
  name: string;
  platform: string;
  appVersion: string;
  enabled: boolean;
  primary: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  lanCertificate: string;
  lastSeenAt: number;
  // 离线期间主工作区已被其他电脑接替：它再以主工作区注册时通知它让位。
  primaryReplaced: boolean;
};
type ClientRecord = {
  clientId: string;
  name: string;
  platform: string;
  appVersion: string;
  connectedDeviceId: string;
  connectedDeviceName: string;
  transport: "lan" | "relay" | "none";
  updatedAt: number;
};
type Job = {
  id: string; ws: WebSocket; deviceId: string; done: boolean; isEventStream: boolean; pendingAck: number; unacked: number;
  resolve?: (response: Response) => void; controller?: ReadableStreamDefaultController<Uint8Array>;
  reader?: ReadableStreamDefaultReader<Uint8Array>;
  wake?: () => void; timer?: ReturnType<typeof setTimeout>; idleTimer?: ReturnType<typeof setTimeout>; maxTimer?: ReturnType<typeof setTimeout>;
  signal?: AbortSignal; onAbort?: () => void;
};
type Frame = Record<string, unknown>;

// 连接后 10 秒内必须注册；电脑每 4 分钟用新令牌重新核验，超过 10 分钟未核验或 90 秒没有任何帧即视为断开。
const registerMs = 10_000;
const authWindowMs = 10 * 60_000;
const silenceMs = 90_000;
// 请求发完后等待响应头的上限（模型生成可能较慢地开始输出）。
const headMs = 120_000;
// 上传空闲与响应流空闲/最大存活上限：防止断开的半开连接或空闲 SSE 长流长时间占住 DO 内存阻止休眠。
// SSE（text/event-stream）到期或空闲后平滑关闭，客户端 EventSource 存活时会自动重连；非 SSE 流超时报错，避免截断响应被当成完整内容。
const uploadIdleMs = 60_000;
const streamIdleMs = 180_000;
const sseMaxStreamMs = 10 * 60_000;
const maxStreamMs = 15 * 60_000;
const configMs = 10_000;
const chunkBytes = 256 * 1024;
// 每个请求最多 4 MiB 未确认：电脑读上传慢时暂停读取上传；客户端读响应慢时延迟向电脑确认，电脑随之放慢。
const windowBytes = 4 * 1024 * 1024;
// Cloudflare 单次请求体上限 100 MB。
const maxBodyBytes = 100 * 1024 * 1024;
const maxJobsPerDevice = 256;
const maxDevices = 10;
const maxClients = 16;
const keepMs = 7 * 24 * 3600_000;
const clientOnlineMs = 120_000;
const chunkFrame = 1;
const bodyFrame = 2;
const nullBodyStatuses = new Set([101, 204, 205, 304]);
// 转给电脑的请求头与回给客户端的响应头；不转发 Cookie 与 Authorization，电脑核对来源后改写为本机地址。
const forwardRequestHeaders = new Set(["accept", "accept-language", "content-type", "content-length", "range", "if-none-match", "if-modified-since", "origin", "referer"]);
const forwardResponseHeaders = new Set(["content-type", "content-range", "accept-ranges", "content-disposition", "cache-control", "etag", "last-modified", "location", "x-content-type-options", "content-security-policy"]);
const offlineMessage = "这台电脑当前没有开启接力，请确认电脑上的 Coda Bot 已打开、登录同一账号并开启接力";
const devicePrefix = "device:";
const clientPrefix = "client:";
const httpsLanAddress = /^https:\/\/(?:\d{1,3}\.){3}\d{1,3}:\d{1,5}$/;
const certificatePem = /^-----BEGIN CERTIFICATE-----[\r\n]+[\s\S]+[\r\n]+-----END CERTIFICATE-----[\r\n]*$/;

const isString = (value: unknown, max: number, min = 0): value is string => typeof value === "string" && value.length >= min && value.length <= max;
const isOptionalString = (value: unknown, max: number) => value === undefined || isString(value, max);
const isOptionalBoolean = (value: unknown) => value === undefined || typeof value === "boolean";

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

function tryClose(ws: WebSocket, code: number, reason: string) {
  try { ws.close(code, reason); } catch { /* 已关闭 */ }
}

// 内网接力的 HTTPS 地址与证书：新格式放在 lanTls；只带 lanAddresses 时视为清空（不广告 HTTP 地址）。
function readLan(frame: Frame): { lanCertificate: string; lanAddresses: string[] } | null | undefined {
  const lanTls = frame.lanTls as { certificate?: unknown; addresses?: unknown } | undefined;
  if (lanTls !== undefined) {
    if (!lanTls || typeof lanTls !== "object" || !isString(lanTls.certificate, 8192, 128) || !certificatePem.test(lanTls.certificate)) return null;
    if (!Array.isArray(lanTls.addresses) || lanTls.addresses.length > 16 || !lanTls.addresses.every(item => isString(item, 128) && httpsLanAddress.test(item))) return null;
    return { lanCertificate: lanTls.certificate.trim(), lanAddresses: lanTls.addresses as string[] };
  }
  if (frame.lanAddresses !== undefined) {
    if (!Array.isArray(frame.lanAddresses) || frame.lanAddresses.length > 16) return null;
    return { lanCertificate: "", lanAddresses: [] };
  }
  return undefined;
}

// 注册与状态帧逐项校验已知字段，忽略未来版本附带的额外元数据。
function validState(frame: Frame) {
  return typeof frame.enabled === "boolean" && isOptionalBoolean(frame.primary) && isOptionalString(frame.primaryDirectory, 4096)
    && (frame.id === undefined || (typeof frame.id === "string" && uuidPattern.test(frame.id))) && readLan(frame) !== null;
}

function validRegister(frame: Frame) {
  return frame.t === "register" && typeof frame.deviceId === "string" && uuidPattern.test(frame.deviceId)
    && typeof frame.name === "string" && frame.name.trim().length >= 1 && frame.name.trim().length <= 100
    && isString(frame.appVersion, 64) && /^[\w.+-]*$/.test(frame.appVersion) && isOptionalString(frame.platform, 40) && validState(frame);
}

export class RelayAccount extends DurableObject<Env> {
  private jobs = new Map<string, Job>();
  private waiters = new Map<string, () => void>();
  private devices?: Map<string, DeviceRecord>;
  private owner?: string;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('{"t":"ping"}', '{"t":"pong"}'));
  }

  async fetch(request: Request) {
    try {
      // 入口已核验令牌并按 SSO 用户 ID 选定实例；这里再核对实例归属，防止任何路径把别的账号送进来。
      const sub = request.headers.get("x-relay-sub") ?? "";
      if (!uuidPattern.test(sub)) return fail(500, "服务暂时不可用，请稍后再试");
      this.owner ??= await this.ctx.storage.get<string>("owner");
      if (!this.owner) await this.ctx.storage.put("owner", this.owner = sub);
      if (this.owner !== sub) return fail(500, "服务暂时不可用，请稍后再试");
      const op = request.headers.get("x-relay-op");
      const device = (request.headers.get("x-relay-device") ?? "").toLowerCase();
      if (op === "agent") return this.accept(request, sub);
      if (op === "devices") return json(200, await this.list());
      if (op === "toggle") return json(200, await this.toggle(device, request.headers.get("x-relay-enabled") === "1"));
      if (op === "client") {
        let body: unknown;
        try { body = await request.json(); } catch { return fail(400, "客户端信息无效"); }
        return json(200, await this.saveClient(body));
      }
      if (op === "forward") return await this.forward(request, device);
      return fail(404, "接口不存在");
    } catch (error) {
      if (error instanceof RelayError) return fail(error.status, error.message);
      console.error(JSON.stringify({ message: "relayAccount fetch failed", op: request.headers.get("x-relay-op"), error: error instanceof Error ? error.message : String(error) }));
      return fail(503, "服务暂时不可用，请稍后再试");
    }
  }

  private async loadDevices() {
    if (!this.devices) {
      const stored = await this.ctx.storage.list<DeviceRecord>({ prefix: devicePrefix });
      this.devices = new Map([...stored.values()].map(item => [item.id, item]));
    }
    return this.devices;
  }

  private async saveDevice(record: DeviceRecord) {
    (await this.loadDevices()).set(record.id, record);
    await this.ctx.storage.put(`${devicePrefix}${record.id}`, record);
  }

  private async removeDevice(id: string) {
    (await this.loadDevices()).delete(id);
    await this.ctx.storage.delete(`${devicePrefix}${id}`);
  }

  private attachment(ws: WebSocket): Attachment | null {
    try {
      const value = ws.deserializeAttachment() as Attachment | null | undefined;
      return value && typeof value === "object" ? value : null;
    } catch {
      return null;
    }
  }

  // 返回某台电脑当前有效的连接；顺带关闭未注册超时、核验过期或长时间无帧的连接。
  private liveSocket(deviceId?: string) {
    const now = Date.now();
    let found: WebSocket | undefined;
    for (const ws of this.ctx.getWebSockets()) {
      if (ws.readyState !== WebSocket.READY_STATE_OPEN) continue;
      const attachment = this.attachment(ws);
      if (!attachment) {
        this.closeSocket(ws, 4400, "missing attachment");
        continue;
      }
      const heardAt = Math.max(attachment.heardAt, this.ctx.getWebSocketAutoResponseTimestamp(ws)?.getTime() ?? 0);
      if (!attachment.device && now - attachment.openedAt > registerMs) this.closeSocket(ws, 4408, "register timeout");
      // 核验窗口过期多因 SSO 暂时不可达：用 4503 让电脑按暂时故障重连，只有令牌被拒才用 4401。
      else if (attachment.device && attachment.authUntil <= now) this.closeSocket(ws, 4503, "auth expired");
      else if (now - heardAt >= silenceMs) this.closeSocket(ws, 4408, "silent");
      else if (deviceId && attachment.device === deviceId) found = ws;
    }
    return found;
  }

  // 主动断开电脑连接时先结束其上的请求，不依赖关闭事件回调。
  private closeSocket(ws: WebSocket, code: number, reason: string) {
    this.dropJobs(ws);
    tryClose(ws, code, reason);
  }

  private view(record: DeviceRecord, now = Date.now()) {
    const online = Boolean(this.liveSocket(record.id));
    const hasLan = Boolean(record.lanCertificate);
    return {
      id: record.id,
      deviceId: record.id,
      name: record.name,
      platform: record.platform,
      appVersion: record.appVersion,
      online,
      enabled: online && record.enabled,
      primary: record.primary,
      primaryDirectory: record.primaryDirectory,
      lanAddresses: hasLan ? record.lanAddresses : [],
      ...(hasLan ? { lanCertificate: record.lanCertificate } : {}),
      lastSeenAt: online ? now : record.lastSeenAt,
    };
  }

  // 同一台电脑的连接只保留一条：电脑连接时先清理失效连接，再接受新的 WebSocket，注册帧到达后才算在线。
  private accept(request: Request, sub: string) {
    if (request.headers.get("upgrade")?.toLowerCase() !== "websocket") return fail(426, "需要 WebSocket 连接");
    const tenant = request.headers.get("x-relay-tenant") as Tenant;
    this.liveSocket();
    if (this.ctx.getWebSockets().length >= maxDevices * 2) return fail(429, "同一账号同时在线的电脑已达到上限");
    const [client, server] = Object.values(new WebSocketPair()) as [WebSocket, WebSocket];
    this.ctx.acceptWebSocket(server);
    const now = Date.now();
    server.serializeAttachment({ sub, tenant, openedAt: now, authUntil: now + authWindowMs, heardAt: now } satisfies Attachment);
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
    try {
      const attachment = this.attachment(ws);
      if (!attachment) return this.closeSocket(ws, 4400, "missing attachment");
      if (typeof message !== "string") {
        if (attachment.device) this.onChunk(ws, new Uint8Array(message));
        return;
      }
      let frame: Frame;
      try { frame = JSON.parse(message) as Frame; } catch { return tryClose(ws, 4400, "invalid frame"); }
      if (!frame || typeof frame !== "object") return tryClose(ws, 4400, "invalid frame");
      if (frame.t === "ping") return trySend(ws, '{"t":"pong"}');
      if (!attachment.device) {
        if (!validRegister(frame)) return tryClose(ws, 4400, "register required");
        return await this.register(ws, frame);
      }
      if (frame.t === "auth" && typeof frame.token === "string") return await this.reauth(ws, frame.token);
      if (frame.t === "state") return validState(frame) ? await this.updateState(ws, frame) : undefined;
      const job = typeof frame.id === "string" ? this.jobs.get(frame.id) : undefined;
      if (!job || job.done || job.ws !== ws) return;
      if (frame.t === "hres") return this.onHead(job, frame);
      if (frame.t === "hend") {
        if (job.resolve) return this.fail(job, 502, "电脑返回的响应无效");
        this.tryCloseController(job);
        return this.finish(job);
      }
      if (frame.t === "herr") return this.fail(job, 502, typeof frame.message === "string" && frame.message ? frame.message.slice(0, 200) : "电脑处理请求失败，请重试");
      if (frame.t === "hack" && typeof frame.n === "number" && frame.n > 0) {
        job.unacked = Math.max(0, job.unacked - frame.n);
        this.armUploadIdle(job);
        job.wake?.();
      }
    } catch (error) {
      console.error(JSON.stringify({ message: "relayAccount webSocketMessage failed", error: error instanceof Error ? error.message : String(error) }));
    }
  }

  async webSocketClose(ws: WebSocket) {
    try { await this.disconnect(ws); } catch (error) {
      console.error(JSON.stringify({ message: "relayAccount webSocketClose failed", error: error instanceof Error ? error.message : String(error) }));
    }
  }

  async webSocketError(ws: WebSocket) {
    try { await this.disconnect(ws); } catch (error) {
      console.error(JSON.stringify({ message: "relayAccount webSocketError failed", error: error instanceof Error ? error.message : String(error) }));
    }
  }

  private async disconnect(ws: WebSocket) {
    this.dropJobs(ws);
    const device = this.attachment(ws)?.device;
    const record = device ? (await this.loadDevices()).get(device) : undefined;
    if (record) await this.saveDevice({ ...record, lastSeenAt: Date.now() });
  }

  // 主工作区每个账号只有一台：设为主工作区时取消其他电脑的标记，在线的立即通知，离线的在重新注册时通知。
  private async demoteOthers(deviceId: string) {
    for (const record of [...(await this.loadDevices()).values()]) {
      if (record.id === deviceId || !record.primary) continue;
      const ws = this.liveSocket(record.id);
      if (ws) trySend(ws, JSON.stringify({ t: "primaryReplaced" }));
      await this.saveDevice({ ...record, primary: false, primaryReplaced: !ws });
    }
  }

  private async register(ws: WebSocket, frame: Frame) {
    const id = (frame.deviceId as string).toLowerCase();
    const devices = await this.loadDevices();
    const existing = devices.get(id);
    if (!existing && devices.size >= maxDevices) {
      const stale = [...devices.values()].filter(item => !this.liveSocket(item.id)).sort((left, right) => left.lastSeenAt - right.lastSeenAt)[0];
      if (!stale) {
        trySend(ws, JSON.stringify({ t: "error", message: "同一账号同时在线的电脑已达到上限" }));
        return tryClose(ws, 4429, "too many devices");
      }
      await this.removeDevice(stale.id);
    }
    // 同一台电脑重连时旧连接让位（关闭码 4000），之后的请求只走新连接。
    for (const other of this.ctx.getWebSockets()) {
      if (other === ws || this.attachment(other)?.device !== id) continue;
      this.closeSocket(other, 4000, "replaced");
    }
    const currentAttachment = this.attachment(ws);
    if (!currentAttachment) return this.closeSocket(ws, 4400, "missing attachment");
    const primaryReplaced = frame.primary === true && existing?.primaryReplaced === true;
    const primary = frame.primary === undefined ? existing?.primary ?? false : frame.primary === true && !primaryReplaced;
    const lan = readLan(frame) ?? { lanCertificate: "", lanAddresses: [] };
    if (frame.primary === true && !primaryReplaced) await this.demoteOthers(id);
    await this.saveDevice({
      id,
      name: (frame.name as string).trim(),
      platform: typeof frame.platform === "string" && frame.platform ? frame.platform : existing?.platform ?? "",
      appVersion: frame.appVersion as string,
      enabled: frame.enabled === true || primary,
      primary,
      primaryDirectory: typeof frame.primaryDirectory === "string" ? frame.primaryDirectory : existing?.primaryDirectory ?? "",
      ...lan,
      lastSeenAt: Date.now(),
      primaryReplaced: false,
    });
    ws.serializeAttachment({ ...currentAttachment, device: id, heardAt: Date.now() } satisfies Attachment);
    trySend(ws, JSON.stringify({ t: "registered" }));
    if (primaryReplaced) trySend(ws, JSON.stringify({ t: "primaryReplaced" }));
  }

  // 电脑每 4 分钟带新令牌重新核验：本地验签后再由 SSO 实时核验，账号必须与连接时相同。
  private async reauth(ws: WebSocket, token: string) {
    try {
      const identity = await verifyToken(this.env, token, ["codaDesktop"]);
      await liveCheck(this.env, token, identity);
      const attachment = this.attachment(ws);
      if (!attachment) return this.closeSocket(ws, 4400, "missing attachment");
      if (identity.sub !== attachment.sub || identity.tenant !== attachment.tenant) throw new RelayError(401, "登录账号已变化");
      ws.serializeAttachment({ ...attachment, authUntil: Date.now() + authWindowMs, heardAt: Date.now() } satisfies Attachment);
    } catch (error) {
      const status = error instanceof RelayError ? error.status : 503;
      const attachment = this.attachment(ws);
      // SSO 暂时不可达时保留连接到核验窗口结束；令牌或账号被拒绝时立即断开。
      if (status !== 401 && status !== 403 && attachment && Date.now() < attachment.authUntil) return;
      const rejected = status === 401 || status === 403;
      trySend(ws, JSON.stringify({ t: "error", message: rejected && error instanceof Error ? error.message : "服务暂时不可用，请稍后再试" }));
      this.closeSocket(ws, rejected ? 4401 : 4503, "auth failed");
    }
  }

  private async updateState(ws: WebSocket, frame: Frame) {
    const id = this.attachment(ws)?.device;
    if (!id) return;
    const record = (await this.loadDevices()).get(id);
    if (!record) return;
    if (frame.primary === true) await this.demoteOthers(id);
    const primary = typeof frame.primary === "boolean" ? frame.primary : record.primary;
    const lan = readLan(frame);
    await this.saveDevice({
      ...record,
      ...(lan ?? {}),
      primary,
      primaryReplaced: false,
      primaryDirectory: typeof frame.primaryDirectory === "string" ? frame.primaryDirectory : record.primaryDirectory,
      enabled: frame.enabled === true || primary,
      lastSeenAt: Date.now(),
    });
    if (typeof frame.id === "string") this.waiters.get(frame.id)?.();
  }

  private async list() {
    const now = Date.now();
    for (const record of [...(await this.loadDevices()).values()]) {
      if (now - record.lastSeenAt >= keepMs && !this.liveSocket(record.id)) await this.removeDevice(record.id);
    }
    const devices = [...this.devices!.values()].map(record => this.view(record, now))
      .sort((left, right) => Number(right.primary) - Number(left.primary) || Number(right.online) - Number(left.online) || right.lastSeenAt - left.lastSeenAt);
    const clients = [...(await this.ctx.storage.list<ClientRecord>({ prefix: clientPrefix })).values()]
      .filter(item => now - item.updatedAt < keepMs)
      .map(item => ({ ...item, id: item.clientId, online: now - item.updatedAt < clientOnlineMs, lastSeenAt: item.updatedAt }))
      .sort((left, right) => right.updatedAt - left.updatedAt);
    return { devices, clients };
  }

  // 打开或关闭某台电脑的接力：转给电脑切换，等电脑回报新状态。
  private async toggle(deviceId: string, enabled: boolean) {
    const ws = this.liveSocket(deviceId);
    if (!ws) throw new RelayError(503, "这台电脑当前不在线，请确认电脑上的 Coda Bot 已打开并登录同一账号");
    const id = crypto.randomUUID();
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.waiters.delete(id);
        reject(new RelayError(504, "电脑没有响应，请稍后再试"));
      }, configMs);
      this.waiters.set(id, () => {
        clearTimeout(timer);
        this.waiters.delete(id);
        resolve();
      });
      trySend(ws, JSON.stringify({ t: "config", id, enabled }));
    });
    const record = (await this.loadDevices()).get(deviceId);
    if (!record) throw new RelayError(503, offlineMessage);
    return this.view(record);
  }

  // 作为客户端连接电脑的设备（手机、另一台电脑）登记自己的名称与连接对象，供设备列表展示，最多保留 16 个。
  private async saveClient(input: unknown) {
    const body = (input ?? {}) as Record<string, unknown>;
    const transport = body.transport ?? "none";
    if (
      typeof body.clientId !== "string" || !uuidPattern.test(body.clientId)
      || !isString(body.name, 120, 1) || !isOptionalString(body.platform, 40) || !isOptionalString(body.appVersion, 64)
      || !(body.connectedDeviceId === undefined || body.connectedDeviceId === "" || (typeof body.connectedDeviceId === "string" && uuidPattern.test(body.connectedDeviceId)))
      || !isOptionalString(body.connectedDeviceName, 120) || !["lan", "relay", "none"].includes(transport as string)
    ) {
      throw new RelayError(400, "客户端信息无效");
    }
    const record: ClientRecord = {
      clientId: body.clientId.toLowerCase(),
      name: body.name,
      platform: (body.platform as string | undefined) || "mobile",
      appVersion: (body.appVersion as string | undefined) ?? "",
      connectedDeviceId: ((body.connectedDeviceId as string | undefined) ?? "").toLowerCase(),
      connectedDeviceName: (body.connectedDeviceName as string | undefined) ?? "",
      transport: transport as ClientRecord["transport"],
      updatedAt: Date.now(),
    };
    await this.ctx.storage.put(`${clientPrefix}${record.clientId}`, record);
    const stored = [...(await this.ctx.storage.list<ClientRecord>({ prefix: clientPrefix })).values()].sort((left, right) => right.updatedAt - left.updatedAt);
    const expired = stored.filter((item, index) => index >= maxClients || record.updatedAt - item.updatedAt >= keepMs);
    if (expired.length) await this.ctx.storage.delete(expired.map(item => `${clientPrefix}${item.clientId}`));
    return null;
  }

  // 接力请求转给所选电脑：上传内容边读边转，响应边到边回传。
  private async forward(request: Request, deviceId: string) {
    if (request.signal.aborted) return fail(408, "请求已取消");
    const ws = this.liveSocket(deviceId);
    const record = (await this.loadDevices()).get(deviceId);
    if (!ws || !record?.enabled) return fail(503, offlineMessage, { "x-relay-offline": "1" });
    if ([...this.jobs.values()].filter(job => job.ws === ws).length >= maxJobsPerDevice) return fail(503, "接力请求过多，请稍后再试");
    if (Number(request.headers.get("content-length") ?? 0) > maxBodyBytes) return fail(413, "上传内容超过接力上限 100 MB");
    const url = new URL(request.url);
    const headers: Record<string, string> = {};
    request.headers.forEach((value, name) => {
      if (forwardRequestHeaders.has(name) || (name.startsWith("x-coda-") && name !== "x-coda-user" && name !== "x-coda-relay-device")) headers[name] = value;
    });
    const hasBody = Boolean(request.body) && !["GET", "HEAD"].includes(request.method);
    return new Promise<Response>(resolve => {
      const job: Job = { id: crypto.randomUUID(), ws, deviceId, done: false, isEventStream: false, pendingAck: 0, unacked: 0, resolve, signal: request.signal };
      const onAbort = () => this.cancel(job);
      job.onAbort = onAbort;
      this.jobs.set(job.id, job);
      // 客户端离开时通知电脑停止处理（如事件流、生成中的回复）。
      request.signal.addEventListener("abort", onAbort, { once: true });
      trySend(ws, JSON.stringify({ t: "hreq", id: job.id, method: request.method, url: `${url.pathname}${url.search}`, headers, body: hasBody }));
      if (hasBody) void this.pump(job, request.body!);
      else this.waitHead(job);
    });
  }

  private waitHead(job: Job) {
    if (job.timer !== undefined) clearTimeout(job.timer);
    if (!job.done && job.resolve) job.timer = setTimeout(() => this.fail(job, 504, "电脑响应超时，请稍后再试"), headMs);
  }

  private armUploadIdle(job: Job) {
    if (job.done || !job.resolve) return;
    if (job.idleTimer !== undefined) clearTimeout(job.idleTimer);
    job.idleTimer = setTimeout(() => this.fail(job, 408, "上传长时间无进展，已断开"), uploadIdleMs);
  }

  private armStreamIdle(job: Job) {
    if (job.done || job.resolve) return;
    if (job.idleTimer !== undefined) clearTimeout(job.idleTimer);
    job.idleTimer = setTimeout(() => {
      // 顺带巡检电脑连接是否已静默超时；若仍在线，SSE 平滑收口让客户端重连，普通流按超时结束。
      this.liveSocket(job.deviceId);
      if (job.done) return;
      if (job.isEventStream) this.closeStream(job);
      else this.fail(job, 504, "响应流长时间无数据，已断开");
    }, streamIdleMs);
  }

  // 上传内容按 256 KiB 分块转给电脑，未确认超过 4 MiB 时等电脑确认再继续。
  private async pump(job: Job, body: ReadableStream<Uint8Array>) {
    const reader = body.getReader();
    job.reader = reader;
    let received = 0;
    this.armUploadIdle(job);
    try {
      for (;;) {
        const step = await reader.read();
        if (step.done || job.done) break;
        this.armUploadIdle(job);
        received += step.value.byteLength;
        if (received > maxBodyBytes) return this.fail(job, 413, "上传内容超过接力上限 100 MB");
        for (let offset = 0; offset < step.value.byteLength; offset += chunkBytes) {
          while (job.unacked > windowBytes && !job.done) await new Promise<void>(wake => { job.wake = wake; });
          if (job.done) return;
          const piece = step.value.subarray(offset, offset + chunkBytes);
          trySend(job.ws, binaryFrame(bodyFrame, job.id, piece));
          job.unacked += piece.byteLength;
          this.armUploadIdle(job);
        }
      }
      if (job.done) return;
      if (job.idleTimer !== undefined) {
        clearTimeout(job.idleTimer);
        job.idleTimer = undefined;
      }
      trySend(job.ws, JSON.stringify({ t: "hreqend", id: job.id }));
      this.waitHead(job);
    } catch {
      this.fail(job, 400, "上传已中断");
    } finally {
      job.reader = undefined;
      if (job.done) await reader.cancel().catch(() => {});
    }
  }

  private onHead(job: Job, frame: Frame) {
    const resolve = job.resolve;
    if (!resolve) return;
    job.resolve = undefined;
    if (job.timer !== undefined) {
      clearTimeout(job.timer);
      job.timer = undefined;
    }
    if (job.idleTimer !== undefined) {
      clearTimeout(job.idleTimer);
      job.idleTimer = undefined;
    }
    const status = typeof frame.status === "number" && frame.status >= 200 && frame.status <= 599 ? frame.status : 502;
    const headers = new Headers();
    for (const [name, value] of Object.entries((frame.headers ?? {}) as Record<string, unknown>)) {
      const lower = name.toLowerCase();
      if (typeof value === "string" && (forwardResponseHeaders.has(lower) || lower.startsWith("x-coda-"))) headers.set(lower, value);
    }
    if (nullBodyStatuses.has(status)) {
      resolve(new Response(null, { status, headers }));
      return this.finish(job);
    }
    job.isEventStream = /^text\/event-stream\b/i.test(headers.get("content-type") ?? "");
    const stream = new ReadableStream<Uint8Array>({
      start: controller => { job.controller = controller; },
      pull: () => this.flushAck(job),
      cancel: () => this.cancel(job),
    }, { highWaterMark: windowBytes / 2, size: chunk => chunk.byteLength });
    this.armStreamIdle(job);
    job.maxTimer = setTimeout(() => {
      if (job.done) return;
      if (job.isEventStream) this.closeStream(job);
      else this.fail(job, 504, "响应流超过最大时长");
    }, job.isEventStream ? sseMaxStreamMs : maxStreamMs);
    resolve(new Response(stream, { status, headers }));
  }

  private onChunk(ws: WebSocket, bytes: Uint8Array) {
    if (bytes.length < 2 || bytes[0] !== chunkFrame) return;
    const idLength = bytes[1]!;
    const job = this.jobs.get(decoder.decode(bytes.subarray(2, 2 + idLength)));
    // 已取消的请求仍可能收到在途数据，直接丢弃。
    if (!job || job.done || job.ws !== ws || !job.controller) return;
    const payload = bytes.slice(2 + idLength);
    try {
      job.controller.enqueue(payload);
    } catch {
      // 客户端流已关闭或中断，通知电脑取消，不向外抛出未捕获异常。
      this.cancel(job);
      return;
    }
    this.armStreamIdle(job);
    job.pendingAck += payload.byteLength;
    if ((job.controller.desiredSize ?? 0) > 0) this.flushAck(job);
  }

  // 客户端读走数据后再向电脑确认，客户端读得慢时电脑自然放慢。
  private flushAck(job: Job) {
    if (job.done || !job.pendingAck) return;
    trySend(job.ws, JSON.stringify({ t: "hack", id: job.id, n: job.pendingAck }));
    job.pendingAck = 0;
  }

  private tryCloseController(job: Job) {
    try { job.controller?.close(); } catch { /* 下游流已关闭或出错 */ }
  }

  private tryErrorController(job: Job, message: string) {
    try { job.controller?.error(new Error(message)); } catch { /* 下游流已关闭或出错 */ }
  }

  private finish(job: Job) {
    if (job.done) return;
    job.done = true;
    if (job.timer !== undefined) clearTimeout(job.timer);
    if (job.idleTimer !== undefined) clearTimeout(job.idleTimer);
    if (job.maxTimer !== undefined) clearTimeout(job.maxTimer);
    if (job.signal && job.onAbort) job.signal.removeEventListener("abort", job.onAbort);
    const reader = job.reader;
    job.reader = undefined;
    if (reader) void reader.cancel().catch(() => {});
    job.timer = undefined;
    job.idleTimer = undefined;
    job.maxTimer = undefined;
    job.resolve = undefined;
    job.controller = undefined;
    this.jobs.delete(job.id);
    job.wake?.();
  }

  private closeStream(job: Job) {
    if (job.done) return;
    trySend(job.ws, JSON.stringify({ t: "hcancel", id: job.id }));
    this.tryCloseController(job);
    this.finish(job);
  }

  private cancel(job: Job) {
    if (job.done) return;
    trySend(job.ws, JSON.stringify({ t: "hcancel", id: job.id }));
    if (job.resolve) job.resolve(fail(408, "请求已取消"));
    else this.tryCloseController(job);
    this.finish(job);
  }

  private fail(job: Job, status: number, message: string) {
    if (job.done) return;
    trySend(job.ws, JSON.stringify({ t: "hcancel", id: job.id }));
    if (job.resolve) job.resolve(fail(status, message));
    else this.tryErrorController(job, message);
    this.finish(job);
  }

  private dropJobs(ws: WebSocket) {
    for (const job of [...this.jobs.values()]) if (job.ws === ws) this.fail(job, 502, "电脑连接已断开，请稍后再试");
  }
}
