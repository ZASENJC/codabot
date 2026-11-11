import { isIP } from "node:net";
import { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { isPrivateNetworkHost } from "@coda/server-kit/net";
import type { SsoDatabase } from "@/utils/sso/database";
import { createSafeOutboundFetch } from "@/utils/sso/database";

export const captchaActions = ["login", "register", "resetPassword"] as const;
export type CaptchaAction = (typeof captchaActions)[number];
export type CaptchaProvider = "turnstile" | "cap";

export type CapPurposeConfig = {
  siteKey: string;
  sealedSecretKey?: string;
};

export type CapConfig = {
  origin: string;
  login: CapPurposeConfig;
  register: CapPurposeConfig;
  resetPassword: CapPurposeConfig;
};

export type TurnstileConfig = {
  enabled: boolean;
  provider?: CaptchaProvider;
  siteKey: string;
  sealedSecretKey?: string;
  cap?: CapConfig;
};

export type SsoPublicCaptcha =
  | {
      provider: "turnstile";
      siteKey: string;
    }
  | {
      provider: "cap";
      origin: string;
      siteKeys: Record<CaptchaAction, string>;
    };

export type SsoAdminCaptchaSummary = {
  enabled: boolean;
  provider: CaptchaProvider;
  siteKey: string;
  secretConfigured: boolean;
  cap: {
    origin: string;
    login: { siteKey: string; secretConfigured: boolean };
    register: { siteKey: string; secretConfigured: boolean };
    resetPassword: { siteKey: string; secretConfigured: boolean };
  };
};

export const turnstileSecretAad = "ssoConfig:turnstile:secret";
export const capTokenPrefix = "cap:";
export const capSiteKeyPattern = /^[A-Za-z0-9_-]{4,128}$/;
const capTokenPartPattern = /^[A-Za-z0-9._-]+$/;
const cspUnsafeCharsPattern = /[;'"*\s\\<>]/;
const cspSafeOriginPattern = /^https:\/\/[a-z0-9.-]+(?::[1-9][0-9]{0,4})?$/;
const dnsLabelPattern = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
const turnstileOrigin = "https://challenges.cloudflare.com";
const capVerifyMaxBytes = 64 * 1024;
const verifyTimeoutMs = 15_000;

export function capSecretAad(origin: string, action: CaptchaAction, siteKey: string): string {
  return `ssoConfig:cap:secret:${origin}:${action}:${siteKey}`;
}

export function normalizeCapOrigin(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  if (cspUnsafeCharsPattern.test(trimmed)) {
    throw Object.assign(new Error("Cap 服务地址包含非法字符"), { status: 400 });
  }
  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    throw Object.assign(new Error("Cap 服务地址必须是合法的 HTTPS 根地址"), { status: 400 });
  }
  if (
    url.protocol !== "https:" ||
    url.origin !== trimmed ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/" ||
    isPrivateNetworkHost(url)
  ) {
    throw Object.assign(new Error("Cap 服务地址必须是公网 HTTPS 根地址，禁止包含路径、凭据或内网/回环地址"), { status: 400 });
  }
  if (!cspSafeOriginPattern.test(url.origin) || cspUnsafeCharsPattern.test(url.origin)) {
    throw Object.assign(new Error("Cap 服务地址格式无效，仅支持标准公网域名或公网 IPv4"), { status: 400 });
  }
  if (isIP(url.hostname) === 0) {
    const labels = url.hostname.split(".");
    const tld = labels[labels.length - 1] ?? "";
    if (
      labels.length < 2 ||
      labels.some(label => !dnsLabelPattern.test(label)) ||
      /^\d+$/.test(tld)
    ) {
      throw Object.assign(new Error("Cap 服务地址域名格式无效"), { status: 400 });
    }
  } else if (isIP(url.hostname) !== 4) {
    throw Object.assign(new Error("Cap 服务地址暂不支持 IPv6 字面量，请使用 HTTPS 域名"), { status: 400 });
  }
  return url.origin;
}

export function validateCapSiteKeysDistinct(keys: Partial<Record<CaptchaAction, string>>): void {
  const nonEmpty: string[] = [];
  for (const action of captchaActions) {
    const key = (keys[action] ?? "").trim();
    if (!key) continue;
    if (!capSiteKeyPattern.test(key)) {
      throw Object.assign(new Error(`Cap ${action} Site Key 格式无效`), { status: 400 });
    }
    nonEmpty.push(key);
  }
  if (new Set(nonEmpty).size !== nonEmpty.length) {
    throw Object.assign(new Error("Cap 登录、注册、重置密码必须使用各自独立的 Site Key，不能重复"), { status: 400 });
  }
}

export function resolveCaptchaProvider(config: TurnstileConfig | null | undefined): CaptchaProvider {
  return config?.provider === "cap" ? "cap" : "turnstile";
}

export function summarizeCaptchaConfig(config: TurnstileConfig | null | undefined): SsoAdminCaptchaSummary {
  return {
    enabled: Boolean(config?.enabled),
    provider: resolveCaptchaProvider(config),
    siteKey: config?.siteKey ?? "",
    secretConfigured: Boolean(config?.sealedSecretKey),
    cap: {
      origin: config?.cap?.origin ?? "",
      login: {
        siteKey: config?.cap?.login?.siteKey ?? "",
        secretConfigured: Boolean(config?.cap?.login?.sealedSecretKey),
      },
      register: {
        siteKey: config?.cap?.register?.siteKey ?? "",
        secretConfigured: Boolean(config?.cap?.register?.sealedSecretKey),
      },
      resetPassword: {
        siteKey: config?.cap?.resetPassword?.siteKey ?? "",
        secretConfigured: Boolean(config?.cap?.resetPassword?.sealedSecretKey),
      },
    },
  };
}

const capPurposeSchema = z.object({
  siteKey: z.string(),
  sealedSecretKey: z.string().optional(),
});

const capConfigSchema = z.object({
  origin: z.string(),
  login: capPurposeSchema,
  register: capPurposeSchema,
  resetPassword: capPurposeSchema,
});

const configSchema = z.object({
  enabled: z.boolean(),
  provider: z.enum(["turnstile", "cap"]).optional(),
  siteKey: z.string(),
  sealedSecretKey: z.string().optional(),
  cap: capConfigSchema.optional(),
});

const verificationSchema = z.object({
  success: z.boolean(),
  hostname: z.string().optional(),
  action: z.string().optional(),
});

const capVerificationSchema = z.object({
  success: z.boolean(),
  error: z.string().optional(),
});

function validateStoredCapConfig(cap: CapConfig): void {
  if (cap.origin) {
    try {
      if (normalizeCapOrigin(cap.origin) !== cap.origin) {
        throw new Error("Cap origin mismatch");
      }
    } catch (cause) {
      throw Object.assign(new Error("人机验证配置无效", { cause }), { status: 503 });
    }
  }
  try {
    validateCapSiteKeysDistinct({
      login: cap.login.siteKey,
      register: cap.register.siteKey,
      resetPassword: cap.resetPassword.siteKey,
    });
  } catch (cause) {
    throw Object.assign(new Error("人机验证配置无效", { cause }), { status: 503 });
  }
  const anySiteKey = captchaActions.some(action => Boolean(cap[action].siteKey.trim()));
  if (anySiteKey && !cap.origin) {
    throw Object.assign(new Error("人机验证配置无效"), { status: 503 });
  }
}

export function createSsoTurnstile(database: SsoDatabase, ssoOrigin: string, customFetch?: typeof fetch) {
  const turnstileFetch = customFetch ?? createSafeOutboundFetch([turnstileOrigin]);
  let cachedCapOrigin = "";
  let cachedCapFetch: typeof fetch | null = null;
  const expectedHostname = new URL(ssoOrigin).hostname;

  function getCapFetch(origin: string): typeof fetch {
    if (customFetch) return customFetch;
    if (cachedCapFetch && cachedCapOrigin === origin) return cachedCapFetch;
    cachedCapOrigin = origin;
    cachedCapFetch = createSafeOutboundFetch([origin], capVerifyMaxBytes, { timeoutMs: verifyTimeoutMs });
    return cachedCapFetch;
  }

  async function readConfig(): Promise<TurnstileConfig | null> {
    const rows = await database.sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'turnstile'` as { value: unknown }[];
    if (!rows.length) return null;
    const parsed = configSchema.safeParse(rows[0]?.value);
    if (!parsed.success) throw Object.assign(new Error("人机验证配置无效"), { status: 503 });
    if (parsed.data.cap) validateStoredCapConfig(parsed.data.cap);
    return parsed.data;
  }

  function isTurnstileReady(config: TurnstileConfig | null): config is TurnstileConfig & { sealedSecretKey: string } {
    return Boolean(config?.siteKey.trim() && config.sealedSecretKey?.trim());
  }

  function isCapReady(config: TurnstileConfig | null): config is TurnstileConfig & { cap: CapConfig } {
    const cap = config?.cap;
    if (!cap?.origin) return false;
    const keys = captchaActions.map(action => cap[action].siteKey.trim());
    if (keys.some(key => !capSiteKeyPattern.test(key))) return false;
    if (new Set(keys).size !== captchaActions.length) return false;
    return captchaActions.every(action => Boolean(cap[action].sealedSecretKey?.trim()));
  }

  function isActive(config: TurnstileConfig | null): boolean {
    if (!config?.enabled) return false;
    return resolveCaptchaProvider(config) === "cap" ? isCapReady(config) : isTurnstileReady(config);
  }

  async function isConfiguredAndActive(): Promise<boolean> {
    return isActive(await readConfig());
  }

  async function publicOptions(): Promise<{ turnstileSiteKey?: string; captcha?: SsoPublicCaptcha }> {
    const config = await readConfig();
    if (!config?.enabled) return {};
    if (resolveCaptchaProvider(config) === "cap") {
      if (!isCapReady(config)) return {};
      return {
        captcha: {
          provider: "cap",
          origin: config.cap.origin,
          siteKeys: {
            login: config.cap.login.siteKey,
            register: config.cap.register.siteKey,
            resetPassword: config.cap.resetPassword.siteKey,
          },
        },
      };
    }
    if (!isTurnstileReady(config)) return {};
    return {
      turnstileSiteKey: config.siteKey,
      captcha: {
        provider: "turnstile",
        siteKey: config.siteKey,
      },
    };
  }

  async function activePageProvider(): Promise<{
    provider: CaptchaProvider;
    capOrigin: string | null;
    trustedCapOrigin: string | null;
  }> {
    try {
      const config = await readConfig();
      const trustedCapOrigin = config?.cap?.origin ? config.cap.origin : null;
      if (config?.enabled && resolveCaptchaProvider(config) === "cap" && isCapReady(config)) {
        return { provider: "cap", capOrigin: config.cap.origin, trustedCapOrigin };
      }
      return { provider: "turnstile", capOrigin: null, trustedCapOrigin };
    } catch {
      // 配置读取异常时 HTML 退回默认严格 CSP，实际接口调用仍由 verify() 严格拒绝。
      return { provider: "turnstile", capOrigin: null, trustedCapOrigin: null };
    }
  }

  async function verifyTurnstile(
    config: TurnstileConfig & { sealedSecretKey: string },
    token: string,
    remoteIp: string | undefined,
    action: CaptchaAction,
  ): Promise<void> {
    if (token.startsWith(capTokenPrefix)) {
      throw Object.assign(new Error("人机验证配置已更新，请刷新页面后重试"), {
        status: 409,
        code: "captcha_config_changed",
      });
    }
    let secret: string;
    try {
      secret = database.unseal<string>(config.sealedSecretKey, turnstileSecretAad);
    } catch (cause) {
      throw Object.assign(new Error("人机验证配置无效", { cause }), { status: 503 });
    }
    const body = new URLSearchParams({ secret, response: token });
    if (remoteIp) body.set("remoteip", remoteIp);
    let response: Response;
    let text: string;
    try {
      response = await turnstileFetch(`${turnstileOrigin}/turnstile/v0/siteverify`, {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body,
        redirect: "error",
        signal: AbortSignal.timeout(verifyTimeoutMs),
      });
      text = await readResponseTextLimited(response);
    } catch (cause) {
      if ((cause as { status?: number })?.status === 502) throw cause;
      throw Object.assign(new Error("人机验证服务暂时不可用", { cause }), { status: 503 });
    }
    if (!response.ok) {
      throw Object.assign(new Error(`人机验证服务响应异常 (${response.status})`), { status: 502 });
    }
    let rawResult: unknown;
    try { rawResult = JSON.parse(text); }
    catch { throw Object.assign(new Error("人机验证响应格式无效"), { status: 502 }); }
    const result = verificationSchema.safeParse(rawResult);
    if (!result.success) throw Object.assign(new Error("人机验证响应格式无效"), { status: 502 });
    if (!result.data.success || result.data.hostname !== expectedHostname || result.data.action !== action) {
      throw Object.assign(new Error("人机验证失败，请重试"), { status: 400 });
    }
  }

  async function verifyCap(
    config: TurnstileConfig & { cap: CapConfig },
    token: string,
    action: CaptchaAction,
  ): Promise<void> {
    if (!token.startsWith(capTokenPrefix)) {
      throw Object.assign(new Error("人机验证配置已更新，请刷新页面后重试"), {
        status: 409,
        code: "captcha_config_changed",
      });
    }
    const rawToken = token.slice(capTokenPrefix.length);
    const parts = rawToken.split(":");
    if (parts.length !== 3 || parts.some(part => !part || !capTokenPartPattern.test(part))) {
      throw Object.assign(new Error("人机验证失败，请重试"), { status: 400 });
    }
    const purpose = config.cap[action];
    if (parts[0] !== purpose.siteKey || !purpose.sealedSecretKey) {
      throw Object.assign(new Error("人机验证失败，请重试"), { status: 400 });
    }
    let secret: string;
    try {
      secret = database.unseal<string>(
        purpose.sealedSecretKey,
        capSecretAad(config.cap.origin, action, purpose.siteKey),
      );
    } catch (cause) {
      throw Object.assign(new Error("人机验证配置无效", { cause }), { status: 503 });
    }
    const capFetch = getCapFetch(config.cap.origin);
    let response: Response;
    let text: string;
    try {
      response = await capFetch(`${config.cap.origin}/${encodeURIComponent(purpose.siteKey)}/siteverify`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Accept: "application/json",
        },
        body: JSON.stringify({ secret, response: rawToken }),
        redirect: "error",
        signal: AbortSignal.timeout(verifyTimeoutMs),
      });
      text = await readResponseTextLimited(response, capVerifyMaxBytes);
    } catch (cause) {
      if ((cause as { status?: number })?.status === 502) throw cause;
      throw Object.assign(new Error("人机验证服务暂时不可用", { cause }), { status: 503 });
    }
    if (response.status >= 500) {
      throw Object.assign(new Error(`人机验证服务响应异常 (${response.status})`), { status: 502 });
    }
    let rawResult: unknown;
    try { rawResult = JSON.parse(text); }
    catch { throw Object.assign(new Error("人机验证响应格式无效"), { status: 502 }); }
    const result = capVerificationSchema.safeParse(rawResult);
    if (!result.success) throw Object.assign(new Error("人机验证响应格式无效"), { status: 502 });
    if (response.ok && result.data.success) return;
    const errMsg = (result.data.error ?? "").toLowerCase();
    if (errMsg.includes("secret")) {
      throw Object.assign(new Error("人机验证服务密钥配置异常"), { status: 502 });
    }
    if (response.status === 400 || response.status === 403 || response.status === 404 || response.status === 200) {
      throw Object.assign(new Error("人机验证失败，请重试"), { status: 400 });
    }
    throw Object.assign(new Error(`人机验证服务响应异常 (${response.status})`), { status: 502 });
  }

  async function verify(token: string | undefined, remoteIp: string | undefined, action: CaptchaAction): Promise<void> {
    const config = await readConfig();
    if (!isActive(config) || !config) {
      throw Object.assign(new Error("人机验证未启用，当前操作暂不可用"), { status: 403, code: "turnstile_required" });
    }
    if (!token?.trim()) throw Object.assign(new Error("请完成人机验证"), { status: 400 });
    if (token.length > 2048) throw Object.assign(new Error("人机验证令牌无效"), { status: 400 });
    if (resolveCaptchaProvider(config) === "cap") {
      if (!isCapReady(config)) {
        throw Object.assign(new Error("人机验证未启用，当前操作暂不可用"), { status: 403, code: "turnstile_required" });
      }
      await verifyCap(config, token, action);
      return;
    }
    if (!isTurnstileReady(config)) {
      throw Object.assign(new Error("人机验证未启用，当前操作暂不可用"), { status: 403, code: "turnstile_required" });
    }
    await verifyTurnstile(config, token, remoteIp, action);
  }

  return { readConfig, isConfiguredAndActive, publicOptions, activePageProvider, verify };
}

export type SsoTurnstile = ReturnType<typeof createSsoTurnstile>;
