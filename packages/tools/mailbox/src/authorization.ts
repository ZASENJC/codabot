import { createHash, randomBytes, randomUUID } from "node:crypto";
import { createServer } from "node:http";
import { client, exchange, identity, providers } from "./providers";
import { loadState, saveState, serial, type Provider } from "./mailState";

let pending: { directory: string; file: string; controller: AbortController } | undefined;
let lastFailure = "";

export function authorizationStatus(directory: string, file: string) {
  return { pending: pending?.directory === directory && pending.file === file, error: lastFailure };
}
export function cancelAuthorization() {
  pending?.controller.abort();
  pending = undefined;
  lastFailure = "";
}
export async function startAuthorization(directory: string, file: string, provider: Provider, lifecycle?: AbortSignal) {
  const application = client(provider);
  if (!application.id) throw new Error("此版本尚未配置该邮箱的 OAuth 应用");
  if (await loadState(directory)) throw new Error("请先断开已有邮箱");
  cancelAuthorization();
  const controller = new AbortController();
  const { signal } = controller;
  const state = randomBytes(32).toString("base64url");
  const verifier = randomBytes(48).toString("base64url");
  let redirect = "";
  let claimed = false;
  const server = createServer(async (request, response) => {
    const expected = new URL(redirect);
    const callback = URL.parse(request.url ?? "/", expected.origin);
    response.setHeader("Cache-Control", "no-store");
    response.setHeader("Content-Type", "text/plain; charset=utf-8");
    if (!callback || claimed || signal.aborted || request.method !== "GET" || request.headers.host !== expected.host ||
      callback.origin !== expected.origin || callback.pathname !== expected.pathname || callback.searchParams.get("state") !== state) {
      response.writeHead(400).end("无效的邮箱授权回调");
      return;
    }
    claimed = true;
    try {
      const code = callback.searchParams.get("code");
      if (!code || callback.searchParams.has("error")) throw new Error("邮箱授权未完成");
      await serial(directory, async () => {
        signal.throwIfAborted();
        const tokens = await exchange(provider, { grant_type: "authorization_code", code, redirect_uri: redirect, code_verifier: verifier }, signal);
        if (!tokens.refresh_token) throw new Error("邮箱未授予离线读取权限");
        const since = new Date().toISOString();
        const { address, cursor } = await identity(provider, tokens.access_token, signal);
        signal.throwIfAborted();
        if (await loadState(directory)) throw new Error("已有邮箱连接");
        signal.throwIfAborted();
        await saveState(directory, { file, address, cursor, provider, refresh: tokens.refresh_token, since, bindingId: randomUUID(), rule: { kind: "all" } });
      });
      response.end("邮箱已连接，可以返回 Coda。");
    } catch {
      if (!signal.aborted) lastFailure = "邮箱授权未完成，请重新连接。";
      response.writeHead(400).end("邮箱授权未完成，请返回 Coda 重试。");
    } finally {
      if (pending?.controller === controller) pending = undefined;
      controller.abort();
    }
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  if (!address || typeof address === "string") { server.close(); throw new Error("无法打开邮箱授权回调"); }
  if (lifecycle?.aborted) { server.close(); lifecycle.throwIfAborted(); }
  redirect = provider === "gmail" ? `http://127.0.0.1:${address.port}` : `http://localhost:${address.port}/mailbox`;
  pending = { directory, file, controller };
  const expiration = setTimeout(() => {
    if (pending?.controller !== controller) return;
    cancelAuthorization();
    lastFailure = "邮箱授权已超时，请重新连接。";
  }, 5 * 60_000);
  const stop = () => controller.abort();
  lifecycle?.addEventListener("abort", stop, { once: true });
  signal.addEventListener("abort", () => {
    lifecycle?.removeEventListener("abort", stop);
    clearTimeout(expiration);
    if (pending?.controller === controller) pending = undefined;
    server.close();
  }, { once: true });
  const url = new URL(providers[provider].authorize);
  url.search = new URLSearchParams({ client_id: application.id, redirect_uri: redirect, response_type: "code", scope: providers[provider].scope,
    state, code_challenge: createHash("sha256").update(verifier).digest("base64url"), code_challenge_method: "S256",
    ...(provider === "gmail" ? { access_type: "offline", prompt: "consent" } : { prompt: "select_account" }),
  }).toString();
  return { url: url.href };
}
