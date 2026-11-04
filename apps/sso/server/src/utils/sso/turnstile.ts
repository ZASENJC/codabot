import { readResponseTextLimited } from "@coda/identity/oidc";
import type { SsoDatabase } from "@/utils/sso/database";
import { createSafeOutboundFetch } from "@/utils/sso/database";

export type TurnstileConfig = {
  enabled: boolean;
  siteKey: string;
  sealedSecretKey?: string;
};

const turnstileOrigin = "https://challenges.cloudflare.com";

export function createSsoTurnstile(database: SsoDatabase, customFetch?: typeof fetch) {
  const safeFetch = customFetch ?? createSafeOutboundFetch([turnstileOrigin]);

  async function readConfig(): Promise<TurnstileConfig | null> {
    const rows = await database.sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'turnstile'` as { value: TurnstileConfig }[];
    return rows[0]?.value ?? null;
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
    return Boolean(config?.enabled && config.siteKey && config.sealedSecretKey);
  }

  async function isConfiguredAndActive(): Promise<boolean> {
    return isActive(await readConfig());
  }

  async function publicOptions(): Promise<{ turnstileSiteKey?: string }> {
    const config = await readConfig();
    return config?.enabled && config.siteKey ? { turnstileSiteKey: config.siteKey } : {};
  }

  async function verify(token: string | undefined, remoteIp?: string, options: { requireConfigured?: boolean } = {}): Promise<void> {
    const config = await readConfig();
    if (!isActive(config)) {
      if (options.requireConfigured) {
        throw Object.assign(new Error("人机验证未启用，当前操作暂不可用"), { status: 403, code: "turnstile_required" });
      }
      return;
    }
    if (!token) throw Object.assign(new Error("请完成人机验证"), { status: 400 });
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
    } catch (error) {
      if ((error as { status?: number })?.status === 502) throw error;
      throw Object.assign(new Error("人机验证服务暂时不可用"), { status: 503 });
    }
    let result: { success?: boolean } | null = null;
    try { result = JSON.parse(text) as { success?: boolean }; }
    catch { throw Object.assign(new Error("人机验证响应格式无效"), { status: 502 }); }
    if (!response.ok || result?.success !== true) {
      throw Object.assign(new Error("人机验证失败，请重试"), { status: 400 });
    }
  }

  return { readConfig, saveConfig, isConfiguredAndActive, publicOptions, verify };
}

export type SsoTurnstile = ReturnType<typeof createSsoTurnstile>;
