import { createSafeOutboundFetch } from "@coda/identity/oidc";
import { isLinkedModel, linkedAccountOf } from "@coda/contracts/modelCatalog";
import { z } from "zod";
import { access, askSources, forget, gateway, reject, sourceAccess, unavailableSource, type Session, type Source } from "./auth";

export const fetchGateway = createSafeOutboundFetch([gateway], 12 * 1024 * 1024, { timeoutMs: 125000 });
// 图片直接放在响应里，按 base64 计大约能容下 48 MiB 的原图。
export const fetchPicture = createSafeOutboundFetch([gateway], 64 * 1024 * 1024, { timeoutMs: 125000 });

type Reading = { expires: number; pending: Promise<unknown> };
const readings = new WeakMap<Session, Map<string, Reading>>();

// 同一会话短时间内共用一次读取，没读成的不留。
export function remember<T>(session: Session, key: string, load: () => Promise<T>) {
  const known = readings.get(session) ?? new Map<string, Reading>();
  readings.set(session, known);
  const cached = known.get(key);
  if (cached && cached.expires > Date.now()) return cached.pending as Promise<T>;
  const pending = load().catch(cause => {
    if (known.get(key)?.pending === pending) known.delete(key);
    throw cause;
  });
  known.set(key, { expires: Date.now() + 30000, pending });
  return pending;
}

const listing = "sources";
const sourceSchema = z.object({
  sourceId: z.uuid(), version: z.number().int().positive(), status: z.string(),
  tenant: z.enum(["siteA", "siteB"]), label: z.string().trim().min(1).max(256),
  account: z.string().trim().min(1).max(512), capabilities: z.array(z.string()),
});

// 还没有解除的关联账号。
export async function linkedSources(session: Session) {
  if (!session.linked) return [];
  return remember(session, listing, async () => {
    const { sources } = z.object({ sources: z.array(z.unknown()) }).parse(await askSources(session));
    return sources.flatMap((raw): Source[] => {
      const { success, data } = sourceSchema.safeParse(raw);
      if (!success) return [];
      const { sourceId: id, version, tenant, label, account, status, capabilities } = data;
      const media = status === "active" && capabilities.includes("media");
      return [{ key: `linked:${id}:${version}:`, id, version, tenant, label, account, media }];
    });
  });
}

// 一次网关调用由谁付费：主账号自己，或它关联的一个站点账号。同一任务的提交、查询和下载始终用同一个。
export type Payer = { session: Session; source?: Source };

// 模型编号写明由谁付费。关联已经解除或重新关联过时返回空，不换成别的账号。没有来源权限时看不到关联，不能算解除。
export async function payerOf(session: Session, modelId: string): Promise<Payer | undefined> {
  if (!isLinkedModel(modelId)) return { session };
  if (!session.linked) reject(403, unavailableSource);
  const source = (await linkedSources(session)).find(item => item.key === linkedAccountOf(modelId));
  return source && { session, source };
}

export function credential({ session, source }: Payer) {
  return source ? sourceAccess(session, source) : access(session);
}

// 以付款账号的身份请求网关。关联账号被拒绝时只作废它的令牌和目录，不影响登录，也不换成别的账号付费。
export async function relay(payer: Payer, url: string | URL, init: RequestInit = {}, send = fetchGateway) {
  const { session, source } = payer;
  for (let renewed = false; ; renewed = true) {
    const { token } = await credential(payer);
    const headers = new Headers(init.headers);
    headers.set("Authorization", `Bearer ${token}`);
    const response = await send(url, { ...init, headers });
    if (!source) {
      if (response.status === 401) session.lifetime.abort();
      return response;
    }
    if (response.status !== 401 && response.status !== 403) return response;
    forget(session, source.key, token);
    for (const key of [listing, source.key]) readings.get(session)?.delete(key);
    // 令牌过期时换一张再发一次，请求编号不变。查询不收费，提交要网关确认过没有处理才重发。
    const reply = await response.clone().json().catch(() => null);
    const expired = response.status === 401 && reply?.error?.code === "source_token_expired";
    const untouched = !init.method || init.method === "GET" || response.headers.get("x-coda-no-charge") === "true";
    if (renewed || !expired || !untouched) return response;
    await response.body?.cancel();
  }
}

export async function query(payer: Payer, path: string) {
  const { session, source } = payer;
  const response = await relay(payer, gateway + path, {
    signal: AbortSignal.any([session.lifetime.signal, AbortSignal.timeout(30000)]),
  });
  if (response.ok) return response.json();
  const code: unknown = (await response.json().catch(() => null))?.error?.code;
  // 页面把 401 当作已退出登录，关联账号自己的问题不能这样报。
  if (source && [401, 403].includes(response.status)) reject(403, unavailableSource);
  const message = response.status === 401 ? "请重新登录"
    : code === "source_changed" ? "这个请求由另一个账号提交，可能已经扣费，请勿重复提交" : "网关暂时无法查询该资源";
  const uncharged = response.headers.get("x-coda-no-charge") === "true";
  throw Object.assign(new Error(message), { status: response.status, code, uncharged });
}
