import { randomBytes } from "node:crypto";
import type { OidcTokenAudience, TenantId } from "@coda/identity/oidc";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin } from "@/utils/sso/database";
import type { MailConfig } from "@/utils/sso/mail";
import type { EzpaySnapshot as EzpayMerchantSnapshot } from "@/utils/sso/payConfig";
import {
  capSecretAad,
  captchaActions,
  normalizeCapOrigin,
  resolveCaptchaProvider,
  summarizeCaptchaConfig,
  validateCapSiteKeysDistinct,
  type CapConfig,
  type CapPurposeConfig,
  type TurnstileConfig,
} from "@/utils/sso/turnstile";
import { normalizeWorkerOrigin } from "@/utils/sso/relayRoute";
import { clientSaveSchema, ezpayConfigAad, mailConfigAad, mailSaveSchema, paymentSaveSchema, registrationSaveSchema, relaySaveSchema, sameOrderedStrings, sameStringSet, sha256Hex, turnstileConfigAad, turnstileSaveSchema, validateHttpsRedirectUri } from "@/utils/sso/adminSchemas";
import type { AdminContext, AdminSaveInput, AdminClientSaveInput } from "@/utils/sso/adminContext";
import { writeAudit } from "@/utils/sso/adminActor";

// 邮件、人机验证、注册、支付与 OIDC 客户端配置的管理写入。
export function createAdminSaveSettings(ctx: AdminContext) {
  const { database, sites } = ctx;

  async function saveMail(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = mailSaveSchema.parse(rawInput);
    const originUrl = assertHttpsOrLoopbackOrigin(input.apiBaseUrl, "邮件服务地址");
    const existingRows = await tx`
            SELECT "value" FROM "ssoConfig" WHERE "key" = 'mail' FOR UPDATE
          ` as { value: MailConfig }[];
    const existing = existingRows[0]?.value ?? null;

    let resolvedKey: string;
    if (input.apiKey !== undefined && input.apiKey !== "") {
      resolvedKey = input.apiKey;
    } else if (existing?.sealedApiKey) {
      if (existing.apiBaseUrl !== originUrl.origin) {
        throw Object.assign(new Error("修改邮件服务地址时必须重新提供 API Key"), { status: 400 });
      }
      resolvedKey = database.unseal<string>(existing.sealedApiKey, mailConfigAad);
    } else {
      throw Object.assign(new Error("首次配置邮件服务必须提供 API Key"), { status: 400 });
    }

    const value: MailConfig = {
      provider: "resend",
      apiBaseUrl: originUrl.origin,
      from: input.from,
      sealedApiKey: database.seal(resolvedKey, mailConfigAad),
      apiKeyLast4: resolvedKey.slice(-4),
    };
    await tx`
            INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
            VALUES ('mail', ${value}::jsonb, now())
            ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
          `;

    const beforeSummary = existing
      ? { provider: existing.provider, apiBaseUrl: existing.apiBaseUrl, from: existing.from, apiKeyLast4: existing.apiKeyLast4 }
      : null;
    const afterSummary = {
      provider: value.provider,
      apiBaseUrl: value.apiBaseUrl,
      from: value.from,
      apiKeyLast4: value.apiKeyLast4,
    };
    await writeAudit(tx, {
      actorId,
      targetType: "ssoConfig",
      targetId: "mail",
      beforeSummary,
      afterSummary,
      ip,
    });
    return afterSummary;
  }

  async function saveTurnstile(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = turnstileSaveSchema.parse(rawInput);
    const existingRows = await tx`
            SELECT "value" FROM "ssoConfig" WHERE "key" = 'turnstile' FOR UPDATE
          ` as { value: TurnstileConfig }[];
    const existing = existingRows[0]?.value ?? null;
    const resolvedProvider = input.provider ?? resolveCaptchaProvider(existing);

    const prevSiteKey = existing?.siteKey ?? "";
    if (input.siteKey !== prevSiteKey && input.siteKey !== "" && !input.secretKey) {
      throw Object.assign(new Error("修改 Turnstile Site Key 时必须同时提供对应的 Secret Key"), { status: 400 });
    }
    const sealedSecretKey = input.secretKey
      ? database.seal(input.secretKey, turnstileConfigAad)
      : input.siteKey === ""
        ? undefined
        : existing?.sealedSecretKey;

    let nextCap: CapConfig | undefined = existing?.cap;
    if (input.cap !== undefined) {
      const origin = normalizeCapOrigin(input.cap.origin);
      validateCapSiteKeysDistinct({
        login: input.cap.login.siteKey,
        register: input.cap.register.siteKey,
        resetPassword: input.cap.resetPassword.siteKey,
      });
      const anyCapKeyOrSecret = captchaActions.some(
        action => Boolean(input.cap![action].siteKey) || Boolean(input.cap![action].secretKey),
      );
      if (anyCapKeyOrSecret && !origin) {
        throw Object.assign(new Error("配置 Cap 密钥前必须填写有效的 Cap 服务地址"), { status: 400 });
      }
      const prevOrigin = existing?.cap?.origin ?? "";
      const buildPurpose = (action: (typeof captchaActions)[number]): CapPurposeConfig => {
        const rawPurpose = input.cap![action];
        const prevPurpose = existing?.cap?.[action];
        if (!rawPurpose.siteKey) {
          if (rawPurpose.secretKey) {
            throw Object.assign(new Error(`填写 Cap ${action} Secret Key 时必须同时填写对应的 Site Key`), { status: 400 });
          }
          return { siteKey: "" };
        }
        if (rawPurpose.secretKey) {
          return {
            siteKey: rawPurpose.siteKey,
            sealedSecretKey: database.seal(
              rawPurpose.secretKey,
              capSecretAad(origin, action, rawPurpose.siteKey),
            ),
          };
        }
        if (origin !== prevOrigin) {
          throw Object.assign(new Error("修改 Cap 服务地址时必须重新提供各用途的 Secret Key 或清空对应 Site Key"), { status: 400 });
        }
        if (rawPurpose.siteKey !== (prevPurpose?.siteKey ?? "") || !prevPurpose?.sealedSecretKey) {
          throw Object.assign(new Error(`修改 Cap ${action} Site Key 时必须同时提供对应的 Secret Key`), { status: 400 });
        }
        return {
          siteKey: rawPurpose.siteKey,
          sealedSecretKey: prevPurpose.sealedSecretKey,
        };
      };
      nextCap = {
        origin,
        login: buildPurpose("login"),
        register: buildPurpose("register"),
        resetPassword: buildPurpose("resetPassword"),
      };
    }

    if (input.enabled && resolvedProvider === "turnstile" && (!input.siteKey || !sealedSecretKey)) {
      throw Object.assign(new Error("启用 Turnstile 必须提供 Site Key 与 Secret Key"), { status: 400 });
    }
    if (input.enabled && resolvedProvider === "cap") {
      const capReady = Boolean(nextCap?.origin) && captchaActions.every(
        action => Boolean(nextCap?.[action].siteKey && nextCap?.[action].sealedSecretKey),
      );
      if (!capReady) {
        throw Object.assign(new Error("启用 Cap 必须填写服务地址，并为登录、注册、重置密码分别配置独立的 Site Key 与 Secret Key"), { status: 400 });
      }
      validateCapSiteKeysDistinct({
        login: nextCap!.login.siteKey,
        register: nextCap!.register.siteKey,
        resetPassword: nextCap!.resetPassword.siteKey,
      });
    }

    const value: TurnstileConfig = {
      enabled: input.enabled,
      provider: resolvedProvider,
      siteKey: input.siteKey,
      ...(sealedSecretKey ? { sealedSecretKey } : {}),
      ...(nextCap ? { cap: nextCap } : {}),
    };
    await tx`
            INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
            VALUES ('turnstile', ${value}::jsonb, now())
            ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
          `;

    const beforeSummary = existing ? summarizeCaptchaConfig(existing) : null;
    const afterSummary = summarizeCaptchaConfig(value);
    await writeAudit(tx, {
      actorId,
      targetType: "ssoConfig",
      targetId: "turnstile",
      beforeSummary,
      afterSummary,
      ip,
    });
    return afterSummary;
  }

  // 接力链路：切到 worker 必须填写 Worker 中继地址；切回 server 时保留地址，便于再次切换。
  async function saveRelay(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = relaySaveSchema.parse(rawInput);
    const workerOrigin = normalizeWorkerOrigin(input.workerOrigin);
    if (input.mode === "worker" && !workerOrigin) throw Object.assign(new Error("切换到 Worker 链路前请填写 Worker 中继地址"), { status: 400 });
    const existingRows = await tx`
            SELECT "value" FROM "ssoConfig" WHERE "key" = 'relay' FOR UPDATE
          ` as { value: { mode?: string; workerOrigin?: string } }[];
    const value = { mode: input.mode, workerOrigin };
    await tx`
            INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
            VALUES ('relay', ${value}::jsonb, now())
            ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
          `;
    await writeAudit(tx, {
      actorId,
      targetType: "ssoConfig",
      targetId: "relay",
      beforeSummary: existingRows[0]?.value ?? null,
      afterSummary: value,
      ip,
    });
    return value;
  }

  async function saveRegistration(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = registrationSaveSchema.parse(rawInput);
    const existingRows = await tx`
            SELECT "value" FROM "ssoConfig" WHERE "key" = 'registration' FOR UPDATE
          ` as { value: { enabled?: boolean } }[];
    const beforeSummary = existingRows[0]?.value ?? null;
    const value = { enabled: input.enabled };

    await tx`
            INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
            VALUES ('registration', ${value}::jsonb, now())
            ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
          `;
    await writeAudit(tx, {
      actorId,
      targetType: "ssoConfig",
      targetId: "registration",
      beforeSummary,
      afterSummary: value,
      ip,
    });
    return value;
  }

  async function savePayment(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = paymentSaveSchema.parse(rawInput);
    const validatedOrigin = assertHttpsOrLoopbackOrigin(input.gatewayOrigin, "EZpay 网关地址").origin;
    await tx`SELECT pg_advisory_xact_lock(hashtext('ssoConfig:payEzpay'))`;
    const existingRows = await tx`
            SELECT "value" FROM "ssoConfig" WHERE "key" = 'payEzpay' FOR UPDATE
          ` as {
      value: {
        enabled: boolean;
        gatewayOrigin: string;
        pid: string;
        keyLast4: string;
        sealedMerchant: string;
      };
    }[];
    const existing = existingRows[0]?.value ?? null;

    let resolvedKey: string;
    if (input.merchantKey !== undefined && input.merchantKey !== "") {
      resolvedKey = input.merchantKey;
    } else if (existing?.sealedMerchant) {
      const prev = database.unseal<EzpayMerchantSnapshot>(existing.sealedMerchant, ezpayConfigAad);
      const prevOrigin = assertHttpsOrLoopbackOrigin(prev.gatewayOrigin, "EZpay 网关地址").origin;
      if (prevOrigin !== validatedOrigin || prev.pid !== input.pid) {
        throw Object.assign(new Error("修改网关地址或商户号 pid 时必须重新提供商户密钥"), { status: 400 });
      }
      resolvedKey = prev.merchantKey;
    } else {
      throw Object.assign(new Error("首次配置 EZpay 商户必须提供商户密钥"), { status: 400 });
    }

    const snapshot: EzpayMerchantSnapshot = {
      gatewayOrigin: validatedOrigin,
      pid: input.pid,
      merchantKey: resolvedKey,
    };
    const value = {
      enabled: input.enabled,
      gatewayOrigin: validatedOrigin,
      pid: input.pid,
      keyLast4: resolvedKey.slice(-4),
      sealedMerchant: database.seal(snapshot, ezpayConfigAad),
    };
    await tx`
            INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
            VALUES ('payEzpay', ${value}::jsonb, now())
            ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
          `;

    const beforeSummary = existing
      ? { enabled: existing.enabled, gatewayOrigin: existing.gatewayOrigin, pid: existing.pid, keyLast4: existing.keyLast4 }
      : null;
    const afterSummary = {
      enabled: value.enabled,
      gatewayOrigin: value.gatewayOrigin,
      pid: value.pid,
      keyLast4: value.keyLast4,
    };
    await writeAudit(tx, {
      actorId,
      targetType: "ssoConfig",
      targetId: "payEzpay",
      beforeSummary,
      afterSummary,
      ip,
    });
    return afterSummary;
  }

  async function saveClients(tx: SsoDatabase["sql"], { actorId, rawInput, ip, preParsedClient }: AdminClientSaveInput) {
    const input = preParsedClient ?? clientSaveSchema.parse(rawInput);
    const existingRows = await tx`
            SELECT "clientId", "name", "clientType", "secretHash", "redirectUris",
                   "postLogoutRedirectUris", "allowedTenants", "allowedScopes",
                   "defaultAudience", "allowedAudiences", "requireConsent", "enabled"
            FROM "oidcClients"
            WHERE "clientId" = ${input.clientId}
            FOR UPDATE
          ` as {
      clientId: string;
      name: string;
      clientType: "confidential" | "public";
      secretHash: string | null;
      redirectUris: string[];
      postLogoutRedirectUris: string[];
      allowedTenants: TenantId[];
      allowedScopes: string[];
      defaultAudience: OidcTokenAudience;
      allowedAudiences: OidcTokenAudience[];
      requireConsent: boolean;
      enabled: boolean;
    }[];
    const existing = existingRows[0] ?? null;

    let clientType: "confidential" | "public";
    let defaultAudience: OidcTokenAudience;
    let allowedAudiences: OidcTokenAudience[];
    let allowedTenants: TenantId[];
    let allowedScopes: string[];
    let requireConsent: boolean;
    let redirectUris: string[];
    let postLogoutRedirectUris: string[];

    if (input.clientId === "codaDesktop") {
      if (!input.allowedTenants?.length || !input.allowedScopes?.length) {
        throw Object.assign(new Error("codaDesktop 必须显式提交 allowedTenants 与 allowedScopes"), { status: 400 });
      }
      clientType = "public";
      defaultAudience = "codaGateway";
      allowedAudiences = ["codaGateway", "codaWorkbench"];
      allowedTenants = ["coda", "siteA", "siteB"];
      allowedScopes = Array.from(new Set([...input.allowedScopes, "coda.gateway", "coda.workbench"]));
      requireConsent = false;
      if (input.redirectUris.length !== 1 || input.redirectUris[0] !== "http://127.0.0.1/oidc/callback") {
        throw Object.assign(new Error("codaDesktop 回调地址必须固定为 http://127.0.0.1/oidc/callback"), { status: 400 });
      }
      redirectUris = ["http://127.0.0.1/oidc/callback"];
      postLogoutRedirectUris = Array.from(
        new Set(input.postLogoutRedirectUris.map(u => validateHttpsRedirectUri(u, "登出回调地址"))),
      );
    } else if (input.clientId === "codaWorkbench") {
      if (!input.allowedTenants?.length || !input.allowedScopes?.length) {
        throw Object.assign(new Error("codaWorkbench 必须显式提交 allowedTenants 与 allowedScopes"), { status: 400 });
      }
      clientType = "confidential";
      defaultAudience = "codaWorkbench";
      allowedAudiences = ["codaWorkbench", "codaGateway"];
      allowedTenants = ["coda", "siteA", "siteB"];
      allowedScopes = Array.from(new Set([...input.allowedScopes, "coda.workbench", "coda.gateway"]));
      requireConsent = false;
      redirectUris = Array.from(new Set(input.redirectUris.map(u => validateHttpsRedirectUri(u, "回调地址"))));
      postLogoutRedirectUris = Array.from(
        new Set(input.postLogoutRedirectUris.map(u => validateHttpsRedirectUri(u, "登出回调地址"))),
      );
    } else {
      const targetSiteId = input.clientId === "newApiSiteA" ? "siteA" : "siteB";
      const expectedSiteOrigin = sites.sites.find(s => s.id === targetSiteId)?.origin;
      if (!expectedSiteOrigin) {
        throw Object.assign(new Error(`${targetSiteId} 站点未配置 Origin`), { status: 400 });
      }
      clientType = "confidential";
      defaultAudience = "oidcUserinfo";
      allowedAudiences = ["oidcUserinfo"];
      allowedTenants = ["coda"];
      allowedScopes = ["openid", "profile", "email"];
      requireConsent = true;
      redirectUris = Array.from(
        new Set(
          input.redirectUris.map(u => {
            const normalized = validateHttpsRedirectUri(u, "回调地址");
            if (new URL(normalized).origin !== expectedSiteOrigin) {
              throw Object.assign(new Error(`${input.clientId} 回调地址必须属于站点 ${expectedSiteOrigin}`), { status: 400 });
            }
            return normalized;
          }),
        ),
      );
      postLogoutRedirectUris = Array.from(
        new Set(
          input.postLogoutRedirectUris.map(u => {
            const normalized = validateHttpsRedirectUri(u, "登出回调地址");
            if (new URL(normalized).origin !== expectedSiteOrigin) {
              throw Object.assign(new Error(`${input.clientId} 登出回调地址必须属于站点 ${expectedSiteOrigin}`), { status: 400 });
            }
            return normalized;
          }),
        ),
      );
    }

    let issuedSecret: string | undefined;
    let secretHash: string | null = null;
    if (clientType === "confidential") {
      if (input.rotateSecret || !existing?.secretHash) {
        issuedSecret = randomBytes(32).toString("base64url");
        secretHash = sha256Hex(issuedSecret);
      } else {
        secretHash = existing.secretHash;
      }
    }

    const securityFieldsChanged =
      Boolean(existing) &&
      (existing!.clientType !== clientType ||
        existing!.secretHash !== secretHash ||
        existing!.enabled !== input.enabled ||
        existing!.defaultAudience !== defaultAudience ||
        existing!.requireConsent !== requireConsent ||
        !sameOrderedStrings(existing!.redirectUris, redirectUris) ||
        !sameOrderedStrings(existing!.postLogoutRedirectUris, postLogoutRedirectUris) ||
        !sameStringSet(existing!.allowedTenants, allowedTenants) ||
        !sameStringSet(existing!.allowedScopes, allowedScopes) ||
        !sameStringSet(existing!.allowedAudiences, allowedAudiences));

    await tx`
            INSERT INTO "oidcClients" (
              "clientId", "name", "clientType", "secretHash", "redirectUris",
              "postLogoutRedirectUris", "allowedTenants", "allowedScopes",
              "defaultAudience", "allowedAudiences", "requireConsent", "enabled", "updatedAt"
            ) VALUES (
              ${input.clientId},
              ${input.name},
              ${clientType},
              ${secretHash},
              ${redirectUris}::jsonb,
              ${postLogoutRedirectUris}::jsonb,
              ${allowedTenants}::jsonb,
              ${allowedScopes}::jsonb,
              ${defaultAudience},
              ${allowedAudiences}::jsonb,
              ${requireConsent},
              ${input.enabled},
              now()
            )
            ON CONFLICT ("clientId") DO UPDATE SET
              "name" = EXCLUDED."name",
              "clientType" = EXCLUDED."clientType",
              "secretHash" = EXCLUDED."secretHash",
              "redirectUris" = EXCLUDED."redirectUris",
              "postLogoutRedirectUris" = EXCLUDED."postLogoutRedirectUris",
              "allowedTenants" = EXCLUDED."allowedTenants",
              "allowedScopes" = EXCLUDED."allowedScopes",
              "defaultAudience" = EXCLUDED."defaultAudience",
              "allowedAudiences" = EXCLUDED."allowedAudiences",
              "requireConsent" = EXCLUDED."requireConsent",
              "enabled" = EXCLUDED."enabled",
              "updatedAt" = now()
          `;

    if (securityFieldsChanged) {
      await tx`SELECT "codeHash" FROM "oidcAuthCodes" WHERE "clientId" = ${input.clientId} ORDER BY "codeHash" ASC FOR UPDATE`;
      await tx`SELECT "tokenHash" FROM "oidcRefreshTokens" WHERE "clientId" = ${input.clientId} ORDER BY "tokenHash" ASC FOR UPDATE`;
      await tx`UPDATE "oidcAuthCodes" SET "invalidated" = true WHERE "clientId" = ${input.clientId}`;
      await tx`UPDATE "oidcRefreshTokens" SET "invalidated" = true WHERE "clientId" = ${input.clientId}`;
    }

    const beforeSummary = existing
      ? {
          clientId: existing.clientId,
          name: existing.name,
          clientType: existing.clientType,
          secretConfigured: Boolean(existing.secretHash),
          redirectUris: existing.redirectUris,
          postLogoutRedirectUris: existing.postLogoutRedirectUris,
          allowedTenants: existing.allowedTenants,
          allowedScopes: existing.allowedScopes,
          enabled: existing.enabled,
        }
      : null;
    const afterSummary = {
      clientId: input.clientId,
      name: input.name,
      clientType,
      secretConfigured: Boolean(secretHash),
      secretRotated: Boolean(issuedSecret),
      redirectUris,
      postLogoutRedirectUris,
      allowedTenants,
      allowedScopes,
      defaultAudience,
      allowedAudiences,
      requireConsent,
      enabled: input.enabled,
    };
    await writeAudit(tx, {
      actorId,
      targetType: "oidcClient",
      targetId: input.clientId,
      beforeSummary,
      afterSummary,
      ip,
    });
    return {
      ...afterSummary,
      ...(issuedSecret ? { clientSecret: issuedSecret } : {}),
    };
  }

  return {
    saveMail,
    saveTurnstile,
    saveRegistration,
    saveRelay,
    savePayment,
    saveClients,
  };
}

export type AdminSaveSettings = ReturnType<typeof createAdminSaveSettings>;
