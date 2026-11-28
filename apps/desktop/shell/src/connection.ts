import express from "express";
import { timingSafeEqual } from "node:crypto";
import { once } from "node:events";
import { hostname } from "node:os";
import { posix } from "node:path";
import type { AddressInfo, Socket } from "node:net";
import type { Server } from "node:http";
import { createRemoteConnection } from "@coda/server/remoteConnection";
import { getMobileLinkConfig, getMobileLinkStatus, startMobileLinkRuntime, stopMobileLinkRuntime, suspendMobileLinkRuntime } from "@coda/server/mobileLink";
import { initializeMcpRuntime, stopMcpRuntime } from "@coda/server/mcp";
import { closeModules } from "@coda/server/modules";
import { languageRequest, translateError, translateMessage } from "@coda/server-kit/i18n";

export default async function createDesktopConnection(app: express.Express, directory: string, mcpEntry: string,
  onNavigate: (port: number, remote: boolean) => void, onError: (error: unknown) => void, onLocalApply?: express.RequestHandler,
  internalAuthToken?: string, devFrontend?: express.RequestHandler, beginSwitch?: () => Promise<void>) {
  let current: { connection: Awaited<ReturnType<typeof createRemoteConnection>>; server: Server; sockets: Set<Socket>; port: number };
  let switching = false;
  let closed = false;
  const expectedInternalAuth = internalAuthToken ? Buffer.from(internalAuthToken, "utf8") : undefined;
  const nativePosts = new Set([
    "/api/desktop/ready", "/api/desktop/devtools", "/api/desktop/clipboard/read", "/api/desktop/clipboard/write",
    "/api/desktop/selectSaveFile", "/api/desktop/saveFile",
  ]);

  async function start() {
    const connection = await createRemoteConnection(directory, {
      deviceName: `Coda Bot ${hostname()}`,
      appVersion: app.locals.appVersion,
      validateTarget(source) {
        const target = new URL(source);
        const sharing = getMobileLinkStatus(app);
        const localHost = /^(127\.|localhost$|\[::1\]$)/.test(target.hostname);
        const port = Number(target.port || (target.protocol === "https:" ? 443 : 80));
        if ([...sharing.addresses, sharing.publicUrl].includes(target.origin) ||
          localHost && (port === sharing.port || port === current?.port)) {
          throw new Error("不能连接当前设备自己的服务地址");
        }
      },
      async onChange() {
        await beginSwitch?.();
        switching = true;
        suspendMobileLinkRuntime(app);
        await Promise.all([stopMcpRuntime(), closeModules()]);
      },
      restart() {
        void (async () => {
          await stopGateway();
          if (closed) return;
          await startAndNavigate();
        })().catch(onError);
      },
    });
    if (connection.remote) {
      suspendMobileLinkRuntime(app);
      await stopMcpRuntime();
    } else await startMobileLinkRuntime(app).catch(error => console.error("设备互联启动失败：", error));
    const gateway = express();
    gateway.use(languageRequest);
    let origin = "";
    gateway.use((req, res, next) => {
      if (expectedInternalAuth) {
        const rawAuth = req.headers["x-coda-internal-auth"];
        if (typeof rawAuth !== "string") return void res.sendStatus(403);
        const actualAuth = Buffer.from(rawAuth, "utf8");
        if (actualAuth.length !== expectedInternalAuth.length || !timingSafeEqual(actualAuth, expectedInternalAuth)) {
          return void res.sendStatus(403);
        }
        delete req.headers["x-coda-internal-auth"];
      }
      const localSocket = ["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(req.socket.remoteAddress ?? "");
      const source = req.get("origin");
      const referer = req.get("referer");
      if (!localSocket || `http://${req.get("host")}` !== origin ||
        source !== undefined && source !== origin || referer !== undefined && !referer.startsWith(`${origin}/`)) {
        return void res.sendStatus(403);
      }
      if (switching || closed) return void res.status(409).json({ message: translateMessage("正在切换设备连接，请稍候") });
      res.set("Cache-Control", "no-store");
      if (req.method === "GET" && req.path === "/") {
        const target = new URL(req.originalUrl, origin);
        target.searchParams.set("desktop", "1");
        target.searchParams.delete("mobile");
        if (connection.remote) target.searchParams.set("remote", "1");
        else target.searchParams.delete("remote");
        if (`${target.pathname}${target.search}` !== req.originalUrl) return void res.redirect(`${target.pathname}${target.search}`);
      }
      next();
    });
    if (devFrontend && !connection.remote) {
      gateway.use((req, res, next) => {
        if (!["GET", "HEAD"].includes(req.method) || /^\/(api|mcp|a2a)(\/|$)/i.test(req.path)) return next();
        devFrontend(req, res, next);
      });
    }
    gateway.use("/api/connection", connection.router);
    if (!connection.remote && onLocalApply) gateway.post("/api/desktop/update/apply", onLocalApply);
    gateway.use((req, res, next) => {
      if (!connection.remote) return app(req, res, next);
      if (req.method === "GET" && req.path === "/api/desktop/update" || req.method === "POST" && nativePosts.has(req.path)) {
        return app(req, res, next);
      }
      const path = posix.normalize(decodeURIComponent(req.path).replaceAll("\\", "/")).toLowerCase().replace(/\/$/, "");
      if (path.startsWith("/api/desktop/account/") || path.startsWith("/api/desktop/providers/")) {
        return app(req, res, next);
      }
      if (path === "/api/desktop" || path.startsWith("/api/desktop/")) {
        return void res.status(403).json({ message: translateMessage("请先断开设备连接，再管理本机功能") });
      }
      connection.proxy!(req, res, next);
    });
    gateway.use((error: unknown, _req: express.Request, res: express.Response, next: express.NextFunction) => {
      if (res.headersSent) return next(error);
      res.status(500).json({ message: error instanceof Error ? translateError(error) : translateMessage("设备连接失败") });
    });
    const server = gateway.listen(0, "127.0.0.1");
    const sockets = new Set<Socket>();
    server.on("connection", socket => { sockets.add(socket); socket.once("close", () => sockets.delete(socket)); });
    await once(server, "listening");
    const port = (server.address() as AddressInfo).port;
    origin = `http://127.0.0.1:${port}`;
    if (!connection.remote) {
      await initializeMcpRuntime(
        app,
        origin,
        mcpEntry,
        process.execPath,
        internalAuthToken ? { "x-coda-internal-auth": internalAuthToken } : {},
      );
    }
    return { connection, server, sockets, port };
  }

  async function stopGateway() {
    current?.connection.stop();
    if (!current?.server) return;
    await new Promise<void>(resolve => {
      current.server.close(() => resolve());
      // Bun 的 closeAllConnections 未可靠关闭 SSE，显式释放旧页面的全部连接。
      for (const socket of current.sockets) socket.destroy();
    });
  }

  async function startAndNavigate() {
    current = await start();
    if (closed) { await stopGateway(); stopMobileLinkRuntime(app); await stopMcpRuntime(); return; }
    switching = false;
    onNavigate(current.port, current.connection.remote);
  }

  current = await start();
  return {
    get port() { return current.port; },
    get remote() { return current.connection.remote; },
    async close() {
      closed = true;
      stopMobileLinkRuntime(app);
      const results = await Promise.allSettled([stopGateway(), stopMcpRuntime(), closeModules()]);
      for (const result of results) if (result.status === "rejected") throw result.reason;
    },
    async resume() {
      if (!closed) return;
      closed = false;
      await startAndNavigate();
    },
  };
}
