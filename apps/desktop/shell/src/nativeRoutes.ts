import type { createApp } from "@coda/server/app";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

type Routes = NonNullable<Parameters<typeof createApp>[0]["nativeRoutes"]>;

export function nativeRoutes(base: string, token: string, relayControlToken: string): Routes {
  const auth = { "x-coda-vault-proxy-token": token };
  const failure = () => Object.assign(new Error("桌面原生服务暂时不可用"), { status: 503 });
  return {
    relayControlToken,
    async owns(method, path) {
      const reply = await fetch(`${base}/_control/native/owns`, {
        method: "POST", headers: { ...auth, "content-type": "application/json" }, body: JSON.stringify({ method, path }), redirect: "error",
      }).catch(() => { throw failure(); });
      if (!reply.ok) throw failure();
      const owns = await reply.json();
      if (typeof owns !== "boolean") throw failure();
      return owns;
    },
    async handle(req, res, source) {
      const headers = new Headers(auth);
      headers.set("x-coda-native-source", source.kind);
      if (source.kind !== "local") headers.set("x-coda-native-scope", source.scope);
      for (const key of ["content-type", "accept-language", "x-coda-workspace", "x-coda-desktop", "x-coda-local-client", "x-coda-lease",
        "range", "if-range", "if-none-match", "if-modified-since"]) {
        const value = req.get(key);
        if (value !== undefined) headers.set(key, value);
      }
      const abort = new AbortController();
      res.once("close", () => abort.abort());
      const reply = await fetch(`${base}/_control/native/execute${req.originalUrl}`, {
        method: req.method, headers, redirect: "error", signal: abort.signal,
        // 原始字节正文（工作区写入、素材保存）原样转交，其余仍是已解析的 JSON。
        body: ["GET", "HEAD"].includes(req.method) ? undefined : Buffer.isBuffer(req.body) ? new Uint8Array(req.body) : JSON.stringify(req.body),
      }).catch(() => { throw failure(); });
      res.status(reply.status);
      for (const key of ["content-type", "cache-control", "content-language", "vary",
        "content-length", "content-disposition", "content-range", "accept-ranges", "content-security-policy",
        "x-content-type-options", "last-modified", "etag",
        "x-coda-magpie-generation", "x-coda-magpie-default-model", "x-coda-gateway-models"]) {
        const value = reply.headers.get(key);
        if (value) res.set(key, value);
      }
      if (reply.body) await pipeline(Readable.from(reply.body), res);
      else res.end();
    },
  };
}
