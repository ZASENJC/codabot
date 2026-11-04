import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import { createHash } from "node:crypto";

export default defineConfig({
  plugins: [vue(), {
    name: "cloudOffline",
    enforce: "post",
    generateBundle: { order: "post", handler(_options, bundle) {
      const assets = Object.keys(bundle).filter(name => name.startsWith("assets/")).sort();
      const hash = createHash("sha256");
      for (const name of ["index.html", ...assets]) {
        const entry = bundle[name];
        if (!entry) throw new Error(`离线资源缺失：${name}`);
        hash.update(name).update(entry.type === "chunk" ? entry.code : entry.source);
      }
      const worker = `const assets = ${JSON.stringify(assets.map(name => `/${name}`))};
const paths = new Set(assets);
self.addEventListener("install", event => event.waitUntil((async () => {
  const existing = (await caches.keys()).includes(cacheName);
  const cache = await caches.open(cacheName);
  if (existing) {
    for (const path of ["/", ...assets]) if (!await cache.match(path)) throw new Error("离线缓存不完整");
  } else {
    try {
      for (const path of ["/", ...assets]) {
        const response = await fetch(path, { cache: "no-store", credentials: "omit" });
        if (!response.ok || response.redirected || (path === "/" && !response.headers.get("content-type")?.includes("text/html"))) throw new Error("离线资源下载失败");
        await cache.put(path, response);
      }
    } catch (error) { await caches.delete(cacheName); throw error; }
  }
  await self.skipWaiting();
})()));
self.addEventListener("activate", event => event.waitUntil((async () => {
  for (const name of await caches.keys()) if (name.startsWith("coda.cloud.shell:") && name !== cacheName) await caches.delete(name);
  await self.clients.claim();
})()));
self.addEventListener("fetch", event => {
  const url = new URL(event.request.url);
  if (event.request.method !== "GET" || url.origin !== self.location.origin) return;
  if (event.request.mode === "navigate" && url.pathname === "/") {
    event.respondWith(fetch(event.request).catch(async () => (await caches.open(cacheName)).match("/")));
  } else if (!url.search && paths.has(url.pathname)) {
    event.respondWith((async () => (await (await caches.open(cacheName)).match(url.pathname)) || fetch(event.request))());
  }
});`;
      hash.update(worker);
      const cacheName = `coda.cloud.shell:${hash.digest("hex")}`;
      this.emitFile({ type: "asset", fileName: "cloudServiceWorker.js", source: `const cacheName = ${JSON.stringify(cacheName)};\n${worker}` });
    } },
  }],
  server: { proxy: { "/api/cloud": { target: `http://127.0.0.1:${process.env.CODA_SERVER_PORT || 3000}`, changeOrigin: false } } },
  build: { outDir: "../../../build/cloudWeb", emptyOutDir: true },
});
