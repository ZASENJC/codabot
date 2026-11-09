import { request } from "node:https";
import { brotliDecompressSync, gunzipSync, inflateRawSync, inflateSync } from "node:zlib";

// Windows Bun 1.4 fetch 在 B 站上仍会 ECONNRESET；使用标准 HTTPS 单次请求，不自动重放。
export function biliRequest(url: string, init: RequestInit = {}): Promise<Response> {
  const target = new URL(url);
  if (target.protocol !== "https:" || target.username || target.password ||
    !["bilibili.com", "hdslb.com", "bilivideo.com", "bilivideo.cn"].some(domain =>
      target.hostname === domain || target.hostname.endsWith(`.${domain}`))) {
    throw new Error("B 站返回了不受支持的资源地址");
  }
  const signal = init.signal ? AbortSignal.any([init.signal, AbortSignal.timeout(30000)]) : AbortSignal.timeout(30000);
  if (process.platform === "win32") {
    return new Promise((resolve, reject) => {
      const maxBytes = 10 * 1024 * 1024;
      const headers = new Headers(init.headers);
      headers.set("Accept-Encoding", "identity");
      const req = request(target, { method: "GET", headers: Object.fromEntries(headers), agent: false, signal }, response => {
        const status = response.statusCode ?? 502;
        if (status >= 300 && status < 400) { response.destroy(); reject(new Error("B 站请求不允许重定向")); return; }
        if (Number(response.headers["content-length"]) > maxBytes) { response.destroy(); reject(new Error("B 站响应超过 10 MiB 上限")); return; }
        const chunks: Buffer[] = [];
        let size = 0;
        response.on("error", reject);
        response.on("data", (chunk: Buffer) => {
          size += chunk.length;
          if (size > maxBytes) { response.destroy(new Error("B 站响应超过 10 MiB 上限")); return; }
          chunks.push(chunk);
        });
        response.on("end", () => {
          try {
            let body = Buffer.concat(chunks);
            const encoding = response.headers["content-encoding"];
            if (encoding === "gzip") body = gunzipSync(body, { maxOutputLength: maxBytes });
            else if (encoding === "deflate") {
              // B 站弹幕的 deflate 响应可能不带 zlib 头。
              try { body = inflateSync(body, { maxOutputLength: maxBytes }); }
              catch { body = inflateRawSync(body, { maxOutputLength: maxBytes }); }
            }
            else if (encoding === "br") body = brotliDecompressSync(body, { maxOutputLength: maxBytes });
            else if (encoding && encoding !== "identity") throw new Error("B 站响应压缩格式不受支持");
            const resultHeaders = new Headers();
            for (let index = 0; index < response.rawHeaders.length; index += 2) {
              const name = response.rawHeaders[index]!;
              if (!["content-encoding", "content-length", "transfer-encoding"].includes(name.toLowerCase())) resultHeaders.append(name, response.rawHeaders[index + 1]!);
            }
            resultHeaders.set("Content-Length", String(body.length));
            resolve(new Response([204, 205, 304].includes(status) ? null : body, { status, headers: resultHeaders }));
          } catch (error) { reject(error); }
        });
      });
      req.on("error", reject);
      req.end();
    });
  }
  return fetch(target, {
    ...init,
    redirect: "error",
    keepalive: false,
    signal,
  });
}
