import type { Application, Request, RequestHandler, Response } from "express";
import type { IdentitySession } from "@coda/identity/types";
import { createHash } from "node:crypto";
import { createIdentityHttp } from "@coda/identity/express";
import type { ProjectAccess, ProjectAction } from "@/utils/cloud/types";
import { createCloudDatabase } from "@/utils/cloud/database";
import { createCloudIdentity } from "@/utils/cloud/identity";
import { createCloudProjects } from "@/utils/cloud/projects";
import { createCloudSettings } from "@/utils/cloud/settings";
import { createCloudAssets } from "@/utils/cloud/assets";
import { cloudAssetLimits } from "@/utils/cloud/limits";
import { createCloudObjects } from "@/utils/cloud/objectStorage";
import { createCloudTasks } from "@/utils/cloud/tasks";
import { createCloudMedia } from "@/utils/cloud/media";
import { createCloudChat } from "@/utils/cloud/chat";
import { createCloudAi } from "@/utils/cloud/ai";
import { createCloudModelCatalog } from "@coda/music-server/modelCatalog";
import { retireCloudSync, retireCloudWorkspace } from "@/utils/cloud/retireWorkspace";
import { createCloudRelay } from "@/utils/cloud/relay";
import { createWorkbenchSettings } from "@/utils/cloud/workbenchSettings";
import { createMusicPartner } from "@coda/music-server/partner";
import { createMusicCatalog } from "@coda/music-server/catalog";
import { createMusicSourceUploads } from "@/utils/music/sourceUploads";
import { createMusicRuntime } from "@coda/music-server/runtime";
import { createMusicSources } from "@/utils/music/sources";
import { createBilibiliSources } from "@/utils/music/bilibiliSources";

export async function initialize(app: Application, { dataDirectory }: {
  dataDirectory: string;
}) {
  const origin = process.env.CODA_CLOUD_ORIGIN ?? "";
  const secret = process.env.CODA_CLOUD_SECRET ?? "";
  const modelCatalog = createCloudModelCatalog();
  const downloadOrigins = (process.env.CODA_CLOUD_DOWNLOAD_ORIGINS ?? "").split(",").map(value => value.trim()).filter(Boolean);
  const generationEnabled = process.env.CODA_CLOUD_GENERATION_ENABLED === "1";
  const textEnabled = (process.env.CODA_CLOUD_TEXT_ENABLED ?? "1") === "1";
  if (generationEnabled && !downloadOrigins.length) {
    throw new Error("启用媒体生成必须配置 CODA_CLOUD_DOWNLOAD_ORIGINS");
  }
  const quotaBytes = Number(process.env.CODA_CLOUD_QUOTA_BYTES ?? cloudAssetLimits.defaultQuotaBytes);
  if (!Number.isSafeInteger(quotaBytes) || quotaBytes < 1) throw new Error("云端存储配额必须为正整数字节数");
  const database = await createCloudDatabase(dataDirectory, secret);
  let stopTasks: (() => Promise<void>) | undefined;
  let stopAssets: (() => Promise<void>) | undefined;
  let stopChat: (() => void) | undefined;
  let stopAi: (() => void) | undefined;
  try {
    const identity = createCloudIdentity(database.identityStore, database, {
      cloudOrigin: origin,
      ssoOrigin: process.env.CODA_SSO_ORIGIN,
      gatewayOrigin: process.env.CODA_GATEWAY_ORIGIN,
      workbenchClientSecret: process.env.CODA_WORKBENCH_CLIENT_SECRET,
    });
    const musicPartner = createMusicPartner(identity);
    const musicCatalog = createMusicCatalog(musicPartner);
    const http = createIdentityHttp(identity, origin);
    const projects = createCloudProjects(database);
    const settings = createCloudSettings(database);
    const workbenchSettings = createWorkbenchSettings(database);
    const chat = createCloudChat(database, projects, identity, modelCatalog, textEnabled);
    stopChat = chat.stop;
    const ai = createCloudAi(database, projects, identity, modelCatalog, textEnabled);
    stopAi = ai.stop;
    const objects = createCloudObjects();
    await retireCloudWorkspace(database, objects);
    await retireCloudSync(database, objects);
    const relay = createCloudRelay(identity, origin, process.env.CODA_RELAY_TICKET_SECRET ?? "");
    let tasks: ReturnType<typeof createCloudTasks> | undefined;
    const assets = await createCloudAssets(database, projects, objects, quotaBytes, projectId => tasks?.isBusy(projectId) ?? false);
    stopAssets = assets.stop;
    await assets.migrateLocalFiles();
    await assets.recover();
    const musicUploads = createMusicSourceUploads(database, projects, assets, musicPartner);
    const musicSources = createMusicSources(database, projects, musicUploads, musicPartner);
    const musicRuntime = createMusicRuntime(identity, modelCatalog, musicCatalog);
    const musicBilibili = createBilibiliSources(database, projects, assets, musicUploads, musicCatalog, musicPartner, musicRuntime.models);
    const media = createCloudMedia({ downloadOrigins, assets, musicPartner, identity });
    tasks = createCloudTasks(database, projects, identity, musicRuntime, musicSources, media, generationEnabled, musicPartner);
    stopTasks = tasks.stop;

    // 接力续签由 Worker 服务端调用，凭密封票据与其中的工作台会话实时核验，不带浏览器 Cookie。
    const publicPaths = new Set(["GET /status", "GET /auth/login", "GET /auth/callback", "POST /auth/commit", "GET /relay/exit", "POST /relay/renew"]);
    const identityHeader = "x-coda-user";
    const expectedIdentity = (req: Request, res: Response, session: IdentitySession) => {
      const expected = req.get(identityHeader);
      if (expected === session.userId) return;
      if (expected === undefined && ["GET", "HEAD", "OPTIONS"].includes(req.method)) return;
      res.set("x-coda-identity", "mismatch");
      throw Object.assign(new Error("页面登录身份已变化，请刷新后再操作"), { status: 409 });
    };
    const middleware: RequestHandler = (req, res, next) => {
      try {
        http.assertHost(req);
        res.set({ "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" });
        if (!["GET", "HEAD", "OPTIONS"].includes(req.method)) http.assertOrigin(req);
        const publicPath = publicPaths.has(`${req.method} ${req.path}`);
        if (req.path === "/relay/exit" && req.get("sec-fetch-site") === "cross-site") {
          throw Object.assign(new Error("页面来源无效"), { status: 403 });
        }
        // ACT: 接力回传分段只应答桌面已领取、且同账号同设备的请求，不改变云端状态，按读请求本地验签；领取请求（poll）仍实时核验。
        const isRead = ["GET", "HEAD", "OPTIONS"].includes(req.method) || (req.method === "POST" && req.path === "/tasks/status");
        const requireIntrospect = !isRead;

        if (publicPath) next();
        else if (req.get("authorization") !== undefined) {
          const match = /^Bearer ([A-Za-z0-9._~-]+)$/.exec(req.get("authorization")!);
          if (!match || req.get("cookie") || req.get("sec-fetch-site") === "cross-site") {
            throw Object.assign(new Error("客户端登录凭据无效"), { status: 401 });
          }
          // Bearer 路径仅限桌面设备客户端（azp="codaDesktop"），按 AGENTS.md 规范不读取页面预期身份头。
          void identity.authenticateBearer(match[1]!, { requireIntrospect }).then(session => {
            res.locals.identity = session;
            res.locals.deviceToken = session.deviceToken;
            next();
          }).catch(next);
        } else if (req.method === "POST" && req.path === "/auth/logout") {
          next();
        } else {
          if (req.get("sec-fetch-site") === "cross-site") throw Object.assign(new Error("页面来源无效"), { status: 403 });
          let token: string;
          try { token = http.readToken(req); }
          catch (err) { next(err); return; }
          void identity.authenticate(token, { requireIntrospect }).then(session => {
            res.locals.identity = session;
            if (!(req.method === "GET" && req.path === "/auth/me")) expectedIdentity(req, res, session);
            next();
          }).catch(next);
        }
      } catch (error) { next(error); }
    };

    // 接力模式：浏览器带接力 Cookie 或客户端带 Bearer + x-coda-relay-device 时，除 /api/cloud 外的页面与接口都转给所选桌面执行。
    const relayCookie = origin.startsWith("https:") ? "__Host-codaRelay" : "codaRelay";
    const relayProxy: RequestHandler = (req, res, next) => {
      if (req.path === "/api/cloud" || req.path.startsWith("/api/cloud/")) return next();
      const headerDeviceId = req.get("x-coda-relay-device");
      if (headerDeviceId !== undefined) {
        try {
          http.assertHost(req);
          if (!/^[0-9a-f-]{36}$/.test(headerDeviceId)) throw Object.assign(new Error("接力设备无效"), { status: 400 });
          if (!["GET", "HEAD", "OPTIONS"].includes(req.method)) http.assertOrigin(req);
          const match = /^Bearer ([A-Za-z0-9._~-]+)$/.exec(req.get("authorization") ?? "");
          if (!match || req.get("cookie") || req.get("sec-fetch-site") === "cross-site") {
            throw Object.assign(new Error("客户端登录凭据无效"), { status: 401 });
          }
          void identity.authenticateBearer(match[1]!, { requireIntrospect: !["GET", "HEAD", "OPTIONS"].includes(req.method) })
            .then(session => relay.forward(session.userId, headerDeviceId, req, res))
            .catch(next);
        } catch (error) { next(error); }
        return;
      }
      const deviceId = (req.get("cookie") ?? "").split(";").map(item => item.trim().split("="))
        .find(([name]) => name === relayCookie)?.[1];
      if (!deviceId) return next();
      try {
        http.assertHost(req);
        if (!/^[0-9a-f-]{36}$/.test(deviceId)) throw Object.assign(new Error("接力设备无效"), { status: 400 });
        if (req.get("sec-fetch-site") === "cross-site") throw Object.assign(new Error("页面来源无效"), { status: 403 });
        if (!["GET", "HEAD", "OPTIONS"].includes(req.method)) http.assertOrigin(req);
        // 打开页面时电脑已离线、关闭接力或登录失效：清掉接力 Cookie，回到普通线上 Web，不卡在错误页。
        const page = req.method === "GET" && req.path === "/";
        const cookieOptions = { httpOnly: true, secure: relayCookie.startsWith("__Host-"), sameSite: "lax" as const, path: "/" };
        if (page && (req.query.auth_ticket !== undefined || req.query.auth_error !== undefined)) {
          res.clearCookie(relayCookie, cookieOptions);
          return next();
        }
        const leave = () => {
          res.clearCookie(relayCookie, cookieOptions);
          res.redirect(302, "/");
        };
        let token: string;
        try { token = http.readToken(req); }
        catch (error) { if (page) return leave(); throw error; }
        void identity.authenticate(token, { requireIntrospect: !["GET", "HEAD", "OPTIONS"].includes(req.method) })
          .then(async session => {
            expectedIdentity(req, res, session);
            // 管理员已把链路切到 Worker：本服务不再转发，页面回到线上 Web 后经“接力”重新进入。
            if ((await relay.route(session.credentials.accessToken)).mode === "worker") {
              if (page) return leave();
              throw Object.assign(new Error("接力链路已切换，请回到线上 Web 重新进入"), { status: 409 });
            }
            if (page && !relay.isAvailable(session.userId, deviceId, "server")) return leave();
            if (page && req.query.relay !== "1") return void res.redirect(302, "/?relay=1");
            return relay.forward(session.userId, deviceId, req, res);
          })
          .catch(error => { if (page) leave(); else next(error); });
      } catch (error) { next(error); }
    };

    const runtime = {
      identity, http, projects, settings, workbenchSettings, assets, tasks, media, chat, ai, relay,
      relayCookie, relayProxy, generationEnabled, modelCatalog, musicPartner, musicCatalog, musicUploads, musicSources, musicRuntime, musicBilibili, middleware,
      entitlement: (session: IdentitySession) => identity.entitlement(session),
      logoutSession: async (token: string) => {
        const current = await identity.storedSession(token);
        let cleanupSucceeded = true;
        if (current) {
          const settled = await Promise.allSettled([
            ai.logoutDevice(current.userId, undefined, current.id),
            chat.logoutDevice(current.userId, undefined, current.id),
            tasks.logoutDevice(current),
          ]);
          if (settled.some(item => item.status === "rejected" || (item.value as unknown) === false)) {
            cleanupSucceeded = false;
          }
        }
        const result = await identity.logout(token);
        return {
          upstreamSignedOut: result.upstreamSignedOut,
          relayTokensRevoked: result.relayTokensRevoked && cleanupSucceeded,
        };
      },
      logoutDevice: async (session: IdentitySession, deviceId: string) => {
        await Promise.all([ai.logoutDevice(session.userId, deviceId), chat.logoutDevice(session.userId, deviceId), tasks.logoutDevice(session, deviceId)]);
        return true;
      },
      close: async () => { relay.stop(); await tasks.stop(); await assets.stop(); chat.stop(); ai.stop(); database.close(); },
    };
    app.locals.cloudRuntime = runtime;
    return runtime;
  } catch (error) { await stopTasks?.(); await stopAssets?.(); stopChat?.(); stopAi?.(); database.close(); throw error; }
}

export type CloudRuntime = Awaited<ReturnType<typeof initialize>>;

export function runtime(req: Request): CloudRuntime {
  const value = req.app.locals.cloudRuntime as CloudRuntime | undefined;
  if (!value) throw Object.assign(new Error("当前服务未启用多用户模式"), { status: 503 });
  return value;
}

export function session(req: Request): IdentitySession {
  const identity = req.res?.locals.identity as IdentitySession | undefined;
  if (!identity) throw Object.assign(new Error("请先登录"), { status: 401 });
  return identity;
}

export function access(req: Request, action: ProjectAction): ProjectAccess {
  const token = req.res?.locals.deviceToken as string | undefined;
  const deviceId = token ? createHash("sha256").update(token).digest("hex") : undefined;
  return { channel: token ? "device" : "web", action, ...(deviceId ? { deviceId } : {}) };
}
