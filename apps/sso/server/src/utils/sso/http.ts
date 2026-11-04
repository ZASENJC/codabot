import type { Request, Response, RequestHandler } from "express";
import { assertHttpsOrLoopbackOrigin } from "@/utils/sso/database";

type SsoHttpIdentity = { authenticate(token: string): Promise<unknown> };
type SsoLoginReply = { kind: "authenticated" | "challenge"; token: string; expiresAt: number };

export function createSsoHttp(identity: SsoHttpIdentity, origin: string) {
  const url = assertHttpsOrLoopbackOrigin(origin, "CODA_SSO_ORIGIN");
  const secure = url.protocol === "https:";
  const sessionName = secure ? "__Host-codaSso" : "codaSso";
  const flowName = secure ? "__Host-codaSsoFlow" : "codaSsoFlow";
  // 跳转登录流程：密封的 state、nonce 与 PKCE verifier 绑定在发起登录的浏览器上。
  const federationName = secure ? "__Host-codaSsoFederation" : "codaSsoFederation";
  const cookieOptions = { httpOnly: true, secure, sameSite: "lax" as const, path: "/" };

  function readCookieValues(req: Request, name: string) {
    return (req.headers.cookie ?? "")
      .split(";")
      .map(value => value.trim())
      .filter(value => value.startsWith(`${name}=`))
      .map(value => value.slice(name.length + 1));
  }

  function assertHost(req: Request) {
    if (req.get("host")?.toLowerCase() !== url.host.toLowerCase()) {
      throw Object.assign(new Error("访问地址不匹配"), { status: 403 });
    }
  }

  function assertOrigin(req: Request) {
    assertHost(req);
    if (req.get("origin") !== origin || req.get("sec-fetch-site") === "cross-site") {
      throw Object.assign(new Error("页面来源无效"), { status: 403 });
    }
  }

  function readToken(req: Request, flow = false): string {
    const values = readCookieValues(req, flow ? flowName : sessionName);
    if (values.length !== 1) throw Object.assign(new Error("请先登录"), { status: 401 });
    const value = values[0]!;
    if (!/^[A-Za-z0-9_-]{43}$/.test(value)) throw Object.assign(new Error("登录凭据无效"), { status: 401 });
    return value;
  }

  function tryReadToken(req: Request, flow = false): string | undefined {
    try { return readToken(req, flow); }
    catch { return undefined; }
  }

  function setFederationFlow(res: Response, sealed: string, maxAgeMs: number) {
    res.cookie(federationName, sealed, { ...cookieOptions, maxAge: maxAgeMs });
  }

  // 一次性读取：无论结果如何都清除，回调不能重放同一流程。
  function takeFederationFlow(req: Request, res: Response): string | undefined {
    const values = readCookieValues(req, federationName);
    res.clearCookie(federationName, cookieOptions);
    return values.length === 1 && /^[A-Za-z0-9_.-]{1,3800}$/.test(values[0]!) ? values[0] : undefined;
  }

  function clearSession(res: Response) {
    res.clearCookie(sessionName, cookieOptions);
    res.clearCookie(flowName, cookieOptions);
  }

  const authenticate: RequestHandler = async (req, res, next) => {
    try {
      assertHost(req);
      if (req.get("sec-fetch-site") === "cross-site") throw Object.assign(new Error("页面来源无效"), { status: 403 });
      res.locals.identity = await identity.authenticate(readToken(req));
      next();
    } catch (error) {
      next(error);
    }
  };

  function replyLogin<T extends SsoLoginReply>(res: Response, result: T) {
    const { token, ...data } = result;
    res.cookie(result.kind === "authenticated" ? sessionName : flowName, token, {
      ...cookieOptions,
      maxAge: Math.max(0, result.expiresAt - Date.now()),
    });
    if (result.kind === "authenticated") res.clearCookie(flowName, cookieOptions);
    return data;
  }

  return { sessionName, flowName, assertHost, assertOrigin, readToken, tryReadToken, setFederationFlow, takeFederationFlow, clearSession, authenticate, replyLogin };
}
