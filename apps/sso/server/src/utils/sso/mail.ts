import { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin, createSafeOutboundFetch } from "@/utils/sso/database";

export type MailConfig = {
  provider: "resend";
  apiBaseUrl: string;
  from: string;
  sealedApiKey: string;
  apiKeyLast4: string;
};

export type MailInput = {
  to: string;
  subject: string;
  text: string;
  html: string;
};

const resendResponseSchema = z.object({
  id: z.string().min(1).max(256),
});

export function createSsoMailer(database: SsoDatabase, customFetch?: typeof fetch) {
  async function readConfig(): Promise<MailConfig | null> {
    const rows = await database.sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'mail'` as { value: MailConfig }[];
    return rows[0]?.value ?? null;
  }

  async function saveConfig({
    apiBaseUrl = "https://api.resend.com",
    from,
    apiKey,
  }: {
    apiBaseUrl?: string;
    from: string;
    apiKey?: string;
  }) {
    const originUrl = assertHttpsOrLoopbackOrigin(apiBaseUrl.trim(), "邮件服务地址");
    const existing = await readConfig();
    if (apiKey !== undefined && (apiKey.length < 8 || apiKey !== apiKey.trim())) {
      throw Object.assign(new Error("邮件服务 API Key 格式无效"), { status: 400 });
    }
    if (!apiKey && !existing?.sealedApiKey) {
      throw Object.assign(new Error("首次配置邮件服务必须提供 API Key"), { status: 400 });
    }
    const sealedApiKey = apiKey
      ? database.seal(apiKey, "ssoConfig:mail:apiKey")
      : existing!.sealedApiKey;
    const apiKeyLast4 = apiKey
      ? apiKey.slice(-4)
      : existing!.apiKeyLast4;
    const value: MailConfig = {
      provider: "resend",
      apiBaseUrl: originUrl.origin,
      from: from.trim(),
      sealedApiKey,
      apiKeyLast4,
    };
    await database.sql`
      INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
      VALUES ('mail', ${value}::jsonb, now())
      ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
    `;
    return { provider: value.provider, apiBaseUrl: value.apiBaseUrl, from: value.from, apiKeyLast4: value.apiKeyLast4 };
  }

  async function sendMail(input: MailInput): Promise<void> {
    const config = await readConfig();
    if (!config) throw Object.assign(new Error("邮件服务尚未配置，请联系管理员"), { status: 503 });
    const originUrl = assertHttpsOrLoopbackOrigin(config.apiBaseUrl, "邮件服务地址");
    const apiKey = database.unseal<string>(config.sealedApiKey, "ssoConfig:mail:apiKey");
    const safeFetch = customFetch ?? createSafeOutboundFetch([originUrl.origin]);
    let response: Response;
    let text: string;
    try {
      response = await safeFetch(`${originUrl.origin}/emails`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${apiKey}`,
          "Content-Type": "application/json",
          Accept: "application/json",
        },
        body: JSON.stringify({
          from: config.from,
          to: [input.to],
          subject: input.subject,
          text: input.text,
          html: input.html,
        }),
        redirect: "error",
        signal: AbortSignal.timeout(15000),
      });
      text = await readResponseTextLimited(response);
    } catch (error) {
      if ((error as { status?: number })?.status === 502) throw error;
      throw Object.assign(new Error("邮件服务暂时不可用，请稍后再试"), { status: 503 });
    }
    if (!response.ok) {
      throw Object.assign(new Error("邮件发送失败，请稍后再试"), { status: response.status >= 500 ? 503 : 502 });
    }
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(text);
    } catch {
      throw Object.assign(new Error("邮件服务响应无法解析"), { status: 502 });
    }
    const validated = resendResponseSchema.safeParse(parsedJson);
    if (!validated.success) {
      throw Object.assign(new Error("邮件服务响应结构无效"), { status: 502 });
    }
  }

  return { readConfig, saveConfig, sendMail };
}

export type SsoMailer = ReturnType<typeof createSsoMailer>;
