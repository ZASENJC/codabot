import type { Request, Response, RequestHandler } from "express";

// 只依赖会话认证和登录响应的形状，双站点 facade 与单站点服务都能复用同一套 Cookie/Origin 行为。
type IdentityHttpIdentity = { authenticate(token: string): Promise<unknown> };
type IdentityLoginReply = { kind: "authenticated" | "challenge"; token: string; expiresAt: number };

export function createIdentityHttp(identity: IdentityHttpIdentity, origin: string) {
  const url = new URL(origin);
  if (url.origin !== origin || (url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)))) {
    throw new Error("访问来源必须为 HTTPS Origin；本机调试可使用 HTTP");
  }
  const secure = url.protocol === "https:";
  const sessionName = secure ? "__Host-codaCloud" : "codaCloud";
  const flowName = secure ? "__Host-codaCloudFlow" : "codaCloudFlow";
  const cookieOptions = { httpOnly: true, secure, sameSite: "lax" as const, path: "/" };

  function assertHost(req: Request) {
    if (req.get("host")?.toLowerCase() !== url.host.toLowerCase()) throw Object.assign(new Error("访问地址不匹配"), { status: 403 });
  }

  function assertOrigin(req: Request) {
    assertHost(req);
    if (req.get("origin") !== origin || req.get("sec-fetch-site") === "cross-site") throw Object.assign(new Error("页面来源无效"), { status: 403 });
  }

  function readToken(req: Request, flow = false) {
    const name = flow ? flowName : sessionName;
    const values = (req.headers.cookie ?? "").split(";").map(value => value.trim()).filter(value => value.startsWith(`${name}=`));
    if (values.length !== 1) throw Object.assign(new Error("请先登录"), { status: 401 });
    const value = values[0]!.slice(name.length + 1);
    if (!/^[A-Za-z0-9_-]{43}$/.test(value)) throw Object.assign(new Error("登录凭据无效"), { status: 401 });
    return value;
  }

  function clearSession(res: Response) { res.clearCookie(sessionName, cookieOptions); res.clearCookie(flowName, cookieOptions); }

  const authenticate: RequestHandler = async (req, res, next) => {
    try {
      assertHost(req);
      if (req.get("sec-fetch-site") === "cross-site") throw Object.assign(new Error("页面来源无效"), { status: 403 });
      res.locals.identity = await identity.authenticate(readToken(req));
      next();
    } catch (error) {
      // 普通认证失败不改写共享 Cookie：401 可能来自另一个标签页刚更新的预登录挑战或新会话。
      // 失效 Cookie 继续随请求发送并持续返回 401，直到过期、被登录覆盖或显式 logout 清理。
      next(error);
    }
  };

  function replyLogin<T extends IdentityLoginReply>(res: Response, result: T) {
    const { token, ...data } = result;
    res.cookie(result.kind === "authenticated" ? sessionName : flowName, token, { ...cookieOptions, maxAge: Math.max(0, result.expiresAt - Date.now()) });
    if (result.kind === "authenticated") res.clearCookie(flowName, cookieOptions);
    return data;
  }

  return { assertHost, assertOrigin, readToken, clearSession, authenticate, replyLogin };
}
