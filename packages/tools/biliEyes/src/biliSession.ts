import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { mkdir, readFile, rm, writeAtomic } from "@coda/file";
import { z } from "zod";
import { biliRequest } from "./biliRequest";

export type BiliLoginStatus = {
  phase: "guest" | "ready" | "expired" | "waitingScan" | "waitingConfirm";
  account?: { mid: number; name: string };
  loginId?: string;
  qrUrl?: string;
};
const storedSchema = z.object({ cookie: z.string().min(1).max(8192) }).strict();
const sessions = new Map<string, BiliSession>();
export function biliSession(directory: string) {
  if (!directory) throw new Error("B 站登录需要插件数据目录");
  let session = sessions.get(directory);
  if (!session) { session = new BiliSession(directory); sessions.set(directory, session); }
  return session;
}

function headers(userAgent: string, cookie = "") {
  return {
    "User-Agent": userAgent.trim() || "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
    Referer: "https://www.bilibili.com/",
    ...(cookie ? { Cookie: cookie.includes("=") ? cookie : `SESSDATA=${cookie}` } : {}),
  };
}

export async function loginStatus(cookie: string, userAgent: string, signal?: AbortSignal): Promise<BiliLoginStatus> {
  if (!cookie.trim()) return { phase: "guest" };
  const response = await biliRequest("https://api.bilibili.com/x/web-interface/nav", { headers: headers(userAgent, cookie), signal });
  if (!response.ok) throw new Error(`检查 B 站登录状态失败：HTTP ${response.status}`);
  const result = await response.json();
  if (result.code === -101 || result.code === 0 && result.data?.isLogin === false) return { phase: "expired" };
  if (result.code !== 0 || result.data?.isLogin !== true || !Number.isSafeInteger(result.data.mid) || typeof result.data.uname !== "string") {
    throw new Error(`检查 B 站登录状态失败 (${result.code ?? "invalid"})`);
  }
  return { phase: "ready", account: { mid: result.data.mid, name: result.data.uname } };
}

class BiliSession {
  private pending?: { id: string; key: string; url: string; expires: number };
  private tail: Promise<unknown> = Promise.resolve();
  constructor(private directory: string) {}
  // 管理操作串行，避免退出与扫码回包交错后重新写入旧登录态。
  manage<T>(operation: () => Promise<T>): Promise<T> {
    const next = this.tail.then(operation);
    this.tail = next.catch(() => {});
    return next;
  }
  async cookie(fallback = ""): Promise<string> {
    try { return storedSchema.parse(JSON.parse(await readFile(join(this.directory, "session.json"), "utf8"))).cookie; }
    catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return fallback; throw error; }
  }
  async start(userAgent: string, signal?: AbortSignal): Promise<BiliLoginStatus> {
    this.pending = undefined;
    const response = await biliRequest("https://passport.bilibili.com/x/passport-login/web/qrcode/generate", { headers: headers(userAgent), signal });
    if (!response.ok) throw new Error(`获取 B 站二维码失败：HTTP ${response.status}`);
    const result = await response.json();
    if (result.code !== 0 || typeof result.data?.qrcode_key !== "string" || typeof result.data?.url !== "string") throw new Error("B 站未返回有效二维码");
    const url = new URL(result.data.url);
    if (url.protocol !== "https:" || url.hostname !== "account.bilibili.com" || url.username || url.password) throw new Error("B 站二维码地址无效");
    signal?.throwIfAborted();
    this.pending = { id: randomUUID(), key: result.data.qrcode_key, url: url.href, expires: Date.now() + 180000 };
    return { phase: "waitingScan", loginId: this.pending.id, qrUrl: this.pending.url };
  }
  async poll(id: string, userAgent: string, signal?: AbortSignal): Promise<BiliLoginStatus> {
    const pending = this.pending;
    if (!pending || pending.id !== id) throw new Error("登录请求已取消或被新的二维码替代");
    if (Date.now() >= pending.expires) { this.pending = undefined; return { phase: "expired" }; }
    const response = await biliRequest(`https://passport.bilibili.com/x/passport-login/web/qrcode/poll?qrcode_key=${encodeURIComponent(pending.key)}`, { headers: headers(userAgent), signal });
    if (!response.ok) throw new Error(`检查扫码状态失败：HTTP ${response.status}`);
    const result = await response.json();
    if (result.code !== 0) throw new Error(`检查扫码状态失败 (${result.code ?? "invalid"})`);
    const code = result.data?.code;
    if (code === 86101 || code === 86090) return { phase: code === 86101 ? "waitingScan" : "waitingConfirm", loginId: id, qrUrl: pending.url };
    if (code === 86038) { this.pending = undefined; return { phase: "expired" }; }
    if (code !== 0) throw new Error(`B 站扫码登录失败 (${code ?? "invalid"})`);
    const allowed = new Set(["SESSDATA", "bili_jct", "DedeUserID", "DedeUserID__ckMd5", "sid"]);
    const cookies = new Map<string, string>();
    for (const item of response.headers.getSetCookie()) {
      const pair = item.split(";", 1)[0]!;
      const index = pair.indexOf("=");
      if (index > 0 && allowed.has(pair.slice(0, index)) && pair.slice(index + 1)) cookies.set(pair.slice(0, index), pair.slice(index + 1));
    }
    if (!cookies.has("SESSDATA")) throw new Error("B 站未返回登录凭据，请刷新二维码重新扫码");
    const cookie = [...cookies].map(([name, value]) => `${name}=${value}`).join("; ");
    const status = await loginStatus(cookie, userAgent, signal);
    if (status.phase !== "ready") throw new Error("扫码后未确认 B 站账号在线，请重新登录");
    signal?.throwIfAborted();
    await mkdir(this.directory, { recursive: true });
    await writeAtomic(join(this.directory, "session.json"), JSON.stringify(storedSchema.parse({ cookie })), { mode: 0o600 });
    this.pending = undefined;
    return status;
  }
  cancel(id: string) { if (this.pending?.id === id) this.pending = undefined; }
  async logout() {
    this.pending = undefined;
    await rm(join(this.directory, "session.json"), { force: true });
  }
}
