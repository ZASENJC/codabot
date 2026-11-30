import { once } from "node:events";
import { createServer as createHttpServer } from "node:http";
import { resolve } from "node:path";
import { createServer as createViteServer } from "vite";

// 页面和模块由已鉴权的本机 sidecar 调用中间件提供。独立的 loopback 端口只接受热更新。
export async function createDesktopFrontend(gatewayPort: number) {
  const root = import.meta.dir;
  const repo = resolve(root, "../../..");
  const origin = `http://127.0.0.1:${gatewayPort}`;
  const hmr = createHttpServer((_req, res) => res.writeHead(404).end());
  const viteSocket = createHttpServer();
  hmr.listen(0, "127.0.0.1");
  await once(hmr, "listening");
  const address = hmr.address();
  if (!address || typeof address === "string") throw new Error("无法确定 Vite 热更新端口");
  hmr.on("upgrade", (req, socket, head) => {
    if (req.headers.host !== `127.0.0.1:${address.port}` || req.headers.origin !== origin ||
      req.url?.split("?")[0] !== "/" || !["vite-hmr", "vite-ping"].includes(req.headers["sec-websocket-protocol"] ?? "")) {
      socket.destroy();
      return;
    }
    viteSocket.emit("upgrade", req, socket, head);
  });
  try {
    const vite = await createViteServer({
      root, configFile: resolve(root, "vite.config.ts"), mode: "desktop",
      plugins: [{
        name: "desktop-disable-open-in-editor",
        enforce: "pre",
        configureServer(server) {
          // 与 Vite 内置处理器使用完全相同的 Connect 挂载规则，先于它终止请求。
          server.middlewares.use("/__open-in-editor", (_req, res) => { res.writeHead(403).end(); });
        },
      }],
      server: {
        host: "127.0.0.1", middlewareMode: true, cors: false,
        ws: { server: viteSocket, host: "127.0.0.1", clientPort: address.port },
        fs: { allow: [resolve(root, "index.html"), resolve(root, "src"), resolve(root, "public"),
          resolve(root, "node_modules"), resolve(repo, "packages"), resolve(repo, "node_modules")] },
      },
    });
    return {
      middleware: vite.middlewares,
      async close() {
        try { await vite.close(); } finally { hmr.close(); }
      },
    };
  } catch (error) {
    hmr.close();
    throw error;
  }
}

// 单 Rust 宿主开发入口：仅绑定本机回环临时端口，由 Rust 网关将非 API/MCP/A2A 的 GET/HEAD 请求代理到此端口。
export async function startDesktopVite() {
  const root = import.meta.dir;
  const repo = resolve(root, "../../..");
  const viteSocket = createHttpServer();
  let port = 0;
  const httpServer = createHttpServer((req, res) => {
    if (port === 0 || req.headers.host !== `127.0.0.1:${port}`) {
      res.writeHead(403).end();
      return;
    }
    if (!["GET", "HEAD"].includes(req.method ?? "")) {
      res.writeHead(405).end();
      return;
    }
    vite.middlewares(req, res, () => {
      if (!res.writableEnded) res.writeHead(404).end();
    });
  });
  httpServer.listen(0, "127.0.0.1");
  await once(httpServer, "listening");
  const address = httpServer.address();
  if (!address || typeof address === "string") {
    httpServer.close();
    throw new Error("无法确定 Vite 开发端口");
  }
  port = address.port;
  httpServer.on("upgrade", (req, socket, head) => {
    const origin = req.headers.origin ?? "";
    if (
      req.headers.host !== `127.0.0.1:${port}`
      || !/^http:\/\/127\.0\.0\.1:\d+$/.test(origin)
      || req.url?.split("?")[0] !== "/"
      || !["vite-hmr", "vite-ping"].includes(req.headers["sec-websocket-protocol"] ?? "")
    ) {
      socket.destroy();
      return;
    }
    viteSocket.emit("upgrade", req, socket, head);
  });
  let vite: Awaited<ReturnType<typeof createViteServer>>;
  try {
    vite = await createViteServer({
      root,
      configFile: resolve(root, "vite.config.ts"),
      mode: "desktop",
      plugins: [{
        name: "desktop-disable-open-in-editor",
        enforce: "pre",
        configureServer(server) {
          server.middlewares.use("/__open-in-editor", (_req, res) => { res.writeHead(403).end(); });
        },
      }],
      server: {
        host: "127.0.0.1",
        middlewareMode: true,
        cors: false,
        ws: { server: viteSocket, host: "127.0.0.1", clientPort: port },
        fs: {
          allow: [
            resolve(root, "index.html"),
            resolve(root, "src"),
            resolve(root, "public"),
            resolve(root, "node_modules"),
            resolve(repo, "packages"),
            resolve(repo, "node_modules"),
          ],
        },
      },
    });
    return {
      port,
      async close() {
        try { await vite.close(); } finally { httpServer.close(); }
      },
    };
  } catch (error) {
    httpServer.close();
    throw error;
  }
}
