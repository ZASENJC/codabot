import { lookup } from "node:dns/promises";
import { request, type ClientRequest, type IncomingMessage } from "node:http";
import { request as requestSecure } from "node:https";
import { isIP } from "node:net";
import { Readable } from "node:stream";
import { checkServerIdentity } from "node:tls";
import { classifyIpAddress, classifyNetworkHost, isFakeIpAddress } from "@coda/server-kit/net";
import { t } from "@/lib/i18n";

function invalid(message: string, status = 400): never {
  throw Object.assign(new Error(message), { status });
}

export function remoteAddress(value: string, httpsOnly = false) {
  let url: URL;
  try { url = new URL(value); } catch { return invalid("下载地址无效，请使用完整的 HTTP/HTTPS 地址"); }
  if (!(httpsOnly ? ["https:"] : ["http:", "https:"]).includes(url.protocol) || url.username || url.password) {
    invalid(httpsOnly ? "项目下载仅支持不含账号密码的 HTTPS 地址" : "仅支持不含账号密码的 HTTP/HTTPS 地址");
  }
  const hostInfo = classifyNetworkHost(url.hostname);
  if (!hostInfo.hostname) invalid("下载地址无效，请使用完整的 HTTP/HTTPS 地址");
  url.hostname = hostInfo.hostname;
  if (hostInfo.kind !== "public") invalid("不能下载本机、内网或特殊网络地址的文件", 403);
  url.hash = "";
  return url;
}

function requestFile(url: URL, signal: AbortSignal, accept: string) {
  return new Promise<IncomingMessage>((resolve, reject) => {
    let outgoing: ClientRequest | undefined;
    let incoming: IncomingMessage | undefined;
    const abort = () => { outgoing?.destroy(); incoming?.destroy(); reject(signal.reason); };
    const cleanup = () => signal.removeEventListener("abort", abort);
    signal.addEventListener("abort", abort, { once: true });
    void (async () => {
      signal.throwIfAborted();
      const hostname = url.hostname.replace(/^\[|\]$/g, "");
      let addresses = isIP(hostname) ? [{ address: hostname, family: isIP(hostname) }] : await lookup(hostname, { all: true, verbatim: true });
      signal.throwIfAborted();
      if (addresses.some(item => !["public", "fakeIp"].includes(classifyIpAddress(item.address)))) {
        invalid("不能下载解析到本机、内网或特殊网络地址的文件", 403);
      }
      if (addresses.length && addresses.some(item => isFakeIpAddress(item.address))) {
        // ACT: 仅兼容 TUN 的 fake-IP 答案；固定 DoH 查回真实公网地址，不允许将特殊网段直接作为下载目标。
        const dnsUrl = new URL("https://dns.alidns.com/resolve");
        dnsUrl.searchParams.set("name", hostname);
        dnsUrl.searchParams.set("type", "A");
        const response = await fetch(dnsUrl, { signal, redirect: "error" });
        if (!response.ok) invalid("无法解析下载文件的真实公网地址，请稍后重试", 502);
        const answer = await response.json() as { Status?: number; Answer?: { type?: number; data?: unknown }[] };
        addresses = answer.Status === 0 && Array.isArray(answer.Answer) ? answer.Answer.filter(item => item.type === 1 && typeof item.data === "string").map(item => ({ address: item.data as string, family: 4 })) : [];
        signal.throwIfAborted();
      }
      if (!addresses.length || addresses.some(item => classifyIpAddress(item.address) !== "public")) invalid("不能下载解析到本机、内网或特殊网络地址的文件", 403);
      const address = addresses[0];
      const connection = new URL(url);
      connection.hostname = address.family === 6 ? `[${address.address}]` : address.address;
      // ACT: 固定已校验 IP，保留原 Host 和 TLS 证书域名；Bun 的 request signal 不保证及时结束，改为显式销毁并 reject。
      outgoing = (url.protocol === "https:" ? requestSecure : request)(connection, {
        method: "GET", agent: false, servername: hostname,
        rejectUnauthorized: true, checkServerIdentity: (_servername, certificate) => checkServerIdentity(hostname, certificate),
        headers: { Host: url.host, Accept: accept },
      }, response => {
        incoming = response;
        response.once("close", cleanup);
        if (signal.aborted) { abort(); return; }
        resolve(response);
      });
      outgoing.once("error", error => { cleanup(); reject(error); });
      if (signal.aborted) abort();
      else outgoing.end();
    })().catch(error => { cleanup(); reject(error); });
  });
}

// URL 产物复用相同的 DNS/IP 固定原语；不采用任何重定向目标，也不允许本机供应商结果豁免。
export async function fetchPublicFile(value: string, { signal }: { signal: AbortSignal }): Promise<Response> {
  signal.throwIfAborted();
  const response = await requestFile(remoteAddress(value, true), signal, "*/*");
  const status = response.statusCode ?? 502;
  if (status >= 300 && status < 400) {
    response.destroy();
    throw Object.assign(new Error("禁止跟随生成素材下载重定向"), { status: 502, code: "upstream_redirect_rejected" });
  }
  if (status < 200 || status >= 300) {
    response.destroy();
    invalid(`下载生成结果失败（HTTP ${status}）`, 502);
  }
  if (signal.aborted) { response.destroy(); signal.throwIfAborted(); }
  const headers = new Headers();
  for (let index = 0; index < response.rawHeaders.length; index += 2) {
    headers.append(response.rawHeaders[index]!, response.rawHeaders[index + 1]!);
  }
  if (status === 204 || status === 205) {
    response.destroy();
    return new Response(null, { status, headers });
  }
  const body = Readable.toWeb(response) as ReadableStream<Uint8Array>;
  return new Response(body, { status, headers });
}

export async function downloadPublicFile(value: string, options: { signal: AbortSignal; maxBytes: number; label: string; httpsOnly?: boolean; accept?: string }) {
  const { signal, maxBytes, label, httpsOnly = false, accept = "*/*" } = options;
  let url = remoteAddress(value, httpsOnly);
  for (let redirects = 0; redirects <= 5; redirects++) {
    signal.throwIfAborted();
    const response = await requestFile(url, signal, accept);
    if ([301, 302, 303, 307, 308].includes(response.statusCode ?? 0)) {
      const location = response.headers.location;
      response.destroy();
      if (!location || redirects === 5) invalid("下载重定向无效或超过 5 次，请使用文件直接地址", 502);
      url = remoteAddress(new URL(location, url).href, httpsOnly);
      continue;
    }
    if (!response.statusCode || response.statusCode < 200 || response.statusCode >= 300) {
      response.destroy();
      invalid(t`下载${label}失败（HTTP ${response.statusCode ?? 0}），链接可能失效或需要登录`, 502);
    }
    const tooLarge = () => invalid(t`${label}不能超过 ${maxBytes / 1024 / 1024} MB`, 413);
    if (Number(response.headers["content-length"]) > maxBytes) { response.destroy(); tooLarge(); }
    const chunks: Buffer[] = [];
    let size = 0;
    for await (const chunk of response) {
      signal.throwIfAborted();
      const bytes = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
      size += bytes.length;
      if (size > maxBytes) { response.destroy(); tooLarge(); }
      chunks.push(bytes);
    }
    signal.throwIfAborted();
    return Buffer.concat(chunks, size);
  }
  return invalid("下载重定向无效", 502);
}
