import { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import type { SsoDatabase } from "@/utils/sso/database";
import { createSafeOutboundFetch } from "@/utils/sso/database";

export type TurnstileConfig = {
  enabled: boolean;
  siteKey: string;
  sealedSecretKey?: string;
};

const turnstileOrigin = "https://challenges.cloudflare.com";
const configSchema = z.object({
  enabled: z.boolean(),
  siteKey: z.string(),
  sealedSecretKey: z.string().optional(),
});
const verificationSchema = z.object({
  success: z.boolean(),
  hostname: z.string().optional(),
  action: z.string().optional(),
});

export function createSsoTurnstile(database: SsoDatabase, ssoOrigin: string, customFetch?: typeof fetch) {
  const safeFetch = customFetch ?? createSafeOutboundFetch([turnstileOrigin]);
  const expectedHostname = new URL(ssoOrigin).hostname;

  async function readConfig(): Promise<TurnstileConfig | null> {
    const rows = await database.sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'turnstile'` as { value: unknown }[];
    if (!rows.length) return null;
    const parsed = configSchema.safeParse(rows[0]?.value);
    if (!parsed.success) throw Object.assign(new Error("人机验证配置无效"), { status: 503 });
    return parsed.data;
  }

  async function saveConfig({ enabled, siteKey, secretKey }: { enabled: boolean; siteKey: string; secretKey?: string }) {
    const existing = await readConfig();
    if (secretKey !== undefined && (secretKey.length < 8 || secretKey !== secretKey.trim())) {
      throw Object.assign(new Error("Turnstile Secret Key 格式无效"), { status: 400 });
    }
    if (enabled && (!siteKey.trim() || (!secretKey && !existing?.sealedSecretKey))) {
      throw Object.assign(new Error("启用 Turnstile 必须提供 Site Key 与 Secret Key"), { status: 400 });
    }
    const value: TurnstileConfig = {
      enabled,
      siteKey: siteKey.trim(),
      ...(secretKey
        ? { sealedSecretKey: database.seal(secretKey, "ssoConfig:turnstile:secret") }
        : existing?.sealedSecretKey ? { sealedSecretKey: existing.sealedSecretKey } : {}),
    };
    await database.sql`
      INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
      VALUES ('turnstile', ${value}::jsonb, now())
      ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
    `;
    return { enabled: value.enabled, siteKey: value.siteKey, secretConfigured: Boolean(value.sealedSecretKey) };
  }

  function isActive(config: TurnstileConfig | null): config is TurnstileConfig & { sealedSecretKey: string } {
    return Boolean(config?.enabled && config.siteKey.trim() && config.sealedSecretKey?.trim());
  }

  async function isConfiguredAndActive(): Promise<boolean> {
    return isActive(await readConfig());
  }

  async function publicOptions(): Promise<{ turnstileSiteKey?: string }> {
    const config = await readConfig();
    return isActive(config) ? { turnstileSiteKey: config.siteKey } : {};
  }

  async function verify(token: string | undefined, remoteIp: string | undefined, action: "login" | "register" | "resetPassword"): Promise<void> {
    const config = await readConfig();
    if (!isActive(config)) {
      throw Object.assign(new Error("人机验证未启用，当前操作暂不可用"), { status: 403, code: "turnstile_required" });
    }
    if (!token?.trim()) throw Object.assign(new Error("请完成人机验证"), { status: 400 });
    if (token.length > 2048) throw Object.assign(new Error("人机验证令牌无效"), { status: 400 });
    const secret = database.unseal<string>(config.sealedSecretKey, "ssoConfig:turnstile:secret");
    const body = new URLSearchParams({ secret, response: token });
    if (remoteIp) body.set("remoteip", remoteIp);
    let response: Response;
    let text: string;
    try {
      response = await safeFetch(`${turnstileOrigin}/turnstile/v0/siteverify`, {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body,
        redirect: "error",
        signal: AbortSignal.timeout(15000),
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

  return { readConfig, saveConfig, isConfiguredAndActive, publicOptions, verify };
}

export type SsoTurnstile = ReturnType<typeof createSsoTurnstile>;
