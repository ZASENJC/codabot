import { createHash, randomBytes } from "node:crypto";
import type { FederatedLoginCallback, IdentityLoginInput, IdentityLoginResult, IdentityProfile, IdentityProvider, IdentityRegistrationInput, IdentitySession, IdentityStore } from "./types";

export function identityUserId(profile: IdentityProfile) {
  return createHash("sha256").update(JSON.stringify([profile.issuer, profile.subject])).digest("hex");
}

export function identityTokenHash(token: string) {
  if (!/^[A-Za-z0-9_-]{43}$/.test(token)) throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
  return createHash("sha256").update(token).digest("hex");
}

export function createIdentityService({ provider, store, sessionTtlSeconds = 604800 }: {
  provider: IdentityProvider;
  store: IdentityStore;
  sessionTtlSeconds?: number;
}) {
  const checks = new Map<string, Promise<IdentitySession>>();
  const verifications = new Set<string>();
  const profileVerifiedAt = new Map<string, number>();
  const profileCacheTtlMs = 60_000;

  function sameIdentity(left: IdentityProfile, right: IdentityProfile) {
    if (right.issuer !== provider.issuer || left.issuer !== right.issuer || left.subject !== right.subject) {
      throw Object.assign(new Error("登录身份不一致，请重新登录"), { status: 401 });
    }
  }

  async function complete(result: IdentityLoginResult) {
    const token = randomBytes(32).toString("base64url");
    const id = identityTokenHash(token);
    if (result.kind === "challenge") {
      if (result.challenge.expiresAt <= Date.now()) throw Object.assign(new Error("登录验证已过期"), { status: 401 });
      // 挑战绑定发起站点：之后必须由同一站点的身份服务验证，不能误投到另一个站点。
      await store.saveChallenge({ id, issuer: provider.issuer, challenge: result.challenge, attempts: 0 });
      return {
        kind: "challenge" as const,
        token,
        expiresAt: result.challenge.expiresAt,
        methods: result.challenge.methods,
        ...(result.challenge.passkey ? { passkey: result.challenge.passkey } : {}),
      };
    }
    const profile = await provider.profile(result.credentials);
    sameIdentity(result.profile, profile);
    const expiresAt = Math.min(Date.now() + sessionTtlSeconds * 1000, result.credentials.refreshExpiresAt ?? result.credentials.expiresAt);
    if (expiresAt <= Date.now()) throw Object.assign(new Error("登录凭据已过期"), { status: 401 });
    const session: IdentitySession = { id, userId: identityUserId(profile), profile, credentials: result.credentials, expiresAt };
    if (!(await store.saveSession(session, true))) throw new Error("登录会话保存失败");
    return { kind: "authenticated" as const, token, expiresAt, user: { id: session.userId, username: profile.username, displayName: profile.displayName } };
  }

  async function login(input: IdentityLoginInput) { return complete(await provider.login(input)); }

  async function federatedLogin(input: FederatedLoginCallback) {
    if (!provider.completeFederatedLogin) throw Object.assign(new Error("此账号站点不支持跳转登录"), { status: 400 });
    return complete(await provider.completeFederatedLogin(input));
  }

  async function verify(token: string, input: { method: string; code: string }) {
    const id = identityTokenHash(token);
    if (verifications.has(id)) throw Object.assign(new Error("登录验证正在处理"), { status: 409 });
    verifications.add(id);
    try {
      const flow = await store.getChallenge(id);
      if (!flow || flow.challenge.expiresAt <= Date.now() || flow.attempts >= 5) {
        await store.deleteChallenge(id);
        throw Object.assign(new Error("登录验证已过期，请重新登录"), { status: 401 });
      }
      // 站点不符时直接拒绝，不计次数、不调用上游，避免把挑战误投到另一个站点。
      if (flow.issuer !== provider.issuer) throw Object.assign(new Error("登录验证与当前站点不一致，请重新登录"), { status: 400 });
      if (!flow.challenge.methods.some(method => method.id === input.method)) throw Object.assign(new Error("不支持此验证方式"), { status: 400 });
      await store.saveChallenge({ ...flow, attempts: flow.attempts + 1 });
      const result = await provider.verify(flow.challenge, input);
      await store.deleteChallenge(id);
      return complete(result);
    } finally { verifications.delete(id); }
  }

  async function authenticateStoredSession(id: string, options: { verifyProfile?: boolean } = {}): Promise<IdentitySession> {
    if (!/^[a-f0-9]{64}$/.test(id)) throw Object.assign(new Error("登录已失效"), { status: 401 });
    const checkKey = `${id}:${options.verifyProfile === false ? "skipProfile" : "profile"}`;
    const pending = checks.get(checkKey);
    if (pending) return pending;
    const checking = (async () => {
      let session = await store.getSession(id);
      if (!session || session.expiresAt <= Date.now()) {
        await store.deleteSession(id);
        throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
      }
      try {
        if (session.credentials.expiresAt <= Date.now() + 30000) {
          // ACT: 刷新结果未知时注销本地会话，不循环重放可能已轮换的凭据。
          try {
            if (store.refreshSession) {
              // 锁内重读：其他进程已刷新时凭据已不临期，直接沿用，不再用已轮换的刷新令牌请求上游。
              const refreshed = await store.refreshSession(id, credentials =>
                credentials.expiresAt <= Date.now() + 30000 ? provider.refresh(credentials) : Promise.resolve(credentials));
              if (!refreshed) throw Object.assign(new Error("登录已退出"), { status: 401 });
              session = refreshed;
            } else {
              session.credentials = await provider.refresh(session.credentials);
              if (!(await store.saveSession(session))) throw Object.assign(new Error("登录已退出"), { status: 401 });
            }
            profileVerifiedAt.set(id, Date.now());
          } catch (error) {
            if ((error as { status?: number })?.status === 401) await store.deleteSession(id);
            throw error;
          }
        }
        if (options.verifyProfile === false) return { ...session };
        const lastVerified = profileVerifiedAt.get(id) ?? 0;
        if (Date.now() - lastVerified < profileCacheTtlMs) {
          return { ...session };
        }
        const profile = await provider.profile(session.credentials);
        sameIdentity(session.profile, profile);
        profileVerifiedAt.set(id, Date.now());
        return { ...session, profile };
      } catch (error) {
        if ((error as { status?: number })?.status === 401) {
          profileVerifiedAt.delete(id);
          await store.deleteSession(id);
        }
        throw error;
      }
    })();
    checks.set(checkKey, checking);
    try { return await checking; }
    finally { if (checks.get(checkKey) === checking) checks.delete(checkKey); }
  }

  function authenticate(token: string) { return authenticateStoredSession(identityTokenHash(token)); }

  async function logout(token: string) {
    const id = identityTokenHash(token);
    const session = await store.getSession(id);
    await store.deleteSession(id);
    if (!session) return { upstreamSignedOut: true };
    try { await provider.logout(session.credentials); return { upstreamSignedOut: true }; }
    catch { return { upstreamSignedOut: false }; }
  }

  async function register(input: IdentityRegistrationInput) {
    if (!provider.register) throw Object.assign(new Error("此账号站点不支持注册"), { status: 501 });
    await provider.register(input);
  }

  async function sendRegistrationCode(input: { email: string; turnstileToken?: string }) {
    if (!provider.sendRegistrationCode) throw Object.assign(new Error("此账号站点不支持注册验证码"), { status: 501 });
    await provider.sendRegistrationCode(input);
  }

  return { id: provider.id, issuer: provider.issuer, options: () => provider.options(), register, sendRegistrationCode, login, federatedLogin, verify, authenticate, authenticateStoredSession, logout };
}
