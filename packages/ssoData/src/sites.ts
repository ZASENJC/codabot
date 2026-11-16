import { z } from "zod";
import { createNewApiIdentityProvider, resolveNewApiVerifyPath } from "@coda/identity/newApi";
import { createFederatedSiteProvider } from "@coda/identity/federation";
import { assertPartnerClientConfig, createPartnerClient, createPartnerSigner, type PartnerClientConfig } from "@coda/identity/partnerSignature";
import { createPartnerSiteProvider } from "@coda/identity/partnerSite";
import { modelCatalogEntrySchema, type ModelCatalogEntry } from "@coda/providers/compat";
import { tenantLabels, type SiteId, type TenantId } from "@coda/identity/types";
import { createSafeOutboundFetch } from "@coda/identity/oidc";
import { assertHttpsOrLoopbackOrigin } from "@coda/server-kit/net";

const modelEnvKeys: Record<SiteId, string> = {
  siteA: "CODA_SITE_A_MODELS",
  siteB: "CODA_SITE_B_MODELS",
};

const federationEnvPrefixes: Record<SiteId, string> = {
  siteA: "CODA_SITE_A_OIDC",
  siteB: "CODA_SITE_B_OIDC",
};

const siteEnvPrefixes: Record<SiteId, string> = {
  siteA: "CODA_SITE_A",
  siteB: "CODA_SITE_B",
};

// Coda 合作站点协议的伙伴客户端：`*_PARTNER_CLIENT_ID/SECRET` 优先，未配置时回退音乐连接的 `*_MUSIC_CLIENT_ID/SECRET`
//（站点只登记一个伙伴客户端，两者实为同一组凭据）。音乐连接与站点登录共用此解析，保证用同一个客户端。
// 不完整或格式不合法时返回 error：`LOGIN_MODE=partner` 下启动失败，其余情况按「未配置」处理，与改动前音乐连接的行为一致。
export function readSitePartnerConfig(siteId: SiteId, env: NodeJS.ProcessEnv = process.env): { config: PartnerClientConfig | null; error?: string } {
  const prefix = siteEnvPrefixes[siteId];
  const source = env[`${prefix}_PARTNER_CLIENT_ID`]?.trim() || env[`${prefix}_PARTNER_CLIENT_SECRET`] ? "PARTNER" : "MUSIC";
  const clientId = env[`${prefix}_${source}_CLIENT_ID`]?.trim() ?? "";
  const secret = env[`${prefix}_${source}_CLIENT_SECRET`] ?? "";
  if (!clientId && !secret) return { config: null };
  if (!clientId || !secret.trim()) return { config: null, error: `${prefix}_${source}_CLIENT_ID 与 ${prefix}_${source}_CLIENT_SECRET 必须同时配置` };
  try {
    assertPartnerClientConfig({ clientId, secret }, `${prefix}_${source}`);
  } catch (error) {
    return { config: null, error: (error as Error).message };
  }
  return { config: { clientId, secret } };
}

// 站点登录方式：`password`（默认，SSO 代收站点账密）或 `partner`（跳转站点授权 coda.models）。
function readSiteLoginMode(siteId: SiteId, env: NodeJS.ProcessEnv): "password" | "partner" {
  const name = `${siteEnvPrefixes[siteId]}_LOGIN_MODE`;
  const value = env[name]?.trim() || "password";
  if (value !== "password" && value !== "partner") throw new Error(`${name} 只能是 password 或 partner`);
  return value;
}

// 站点 OIDC 跳转登录只由 SSO 进程配置，网关不读取 OIDC 客户端密钥。合作站点协议的伙伴客户端例外：网关须持有它，
// 才能以 S2S 签名 + `pts_` 会话派发模型调用、读取权益与刷新会话（见 readSitePartnerConfig）。
function readSiteFederation(siteId: SiteId, env: NodeJS.ProcessEnv) {
  const prefix = federationEnvPrefixes[siteId];
  const issuer = env[`${prefix}_ISSUER`]?.trim() ?? "";
  const clientId = env[`${prefix}_CLIENT_ID`]?.trim() ?? "";
  const clientSecret = env[`${prefix}_CLIENT_SECRET`]?.trim() ?? "";
  if (!issuer && !clientId && !clientSecret) return null;
  if (!issuer || !clientId || !clientSecret) {
    throw new Error(`${prefix}_ISSUER、${prefix}_CLIENT_ID 与 ${prefix}_CLIENT_SECRET 必须同时配置`);
  }
  return { issuer, clientId, clientSecret };
}

function parseSiteModels(siteId: SiteId, value: string | undefined): ModelCatalogEntry[] | null {
  if (value === undefined) return null;
  const raw = value.trim() || "[]";
  const name = modelEnvKeys[siteId];
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new Error(`${name} 必须是 JSON 数组`);
  }
  const result = z.array(modelCatalogEntrySchema).safeParse(parsed);
  if (!result.success) {
    throw new Error(`${name} 的模型能力声明无效`);
  }
  const ids = new Set<string>();
  for (const model of result.data) {
    if (ids.has(model.id)) {
      throw new Error(`${name} 包含重复的模型 ID`);
    }
    ids.add(model.id);
  }
  return result.data;
}

export function createSsoSites(env = process.env) {
  const ssoOrigin = env.CODA_SSO_ORIGIN?.trim() ?? "";
  if (!ssoOrigin) throw new Error("CODA_SSO_ORIGIN 必须配置");
  assertHttpsOrLoopbackOrigin(ssoOrigin, "CODA_SSO_ORIGIN");
  // 网关是独立进程，可使用独立域名；未配置时与 SSO 同源，由反向代理把 /v1 转给网关进程。
  const gatewayOrigin = env.CODA_GATEWAY_ORIGIN?.trim() || ssoOrigin;
  assertHttpsOrLoopbackOrigin(gatewayOrigin, "CODA_GATEWAY_ORIGIN");

  const siteConfigs = [
    {
      id: "siteA" as SiteId,
      label: env.CODA_SITE_A_LABEL?.trim() || tenantLabels.siteA,
      origin: env.CODA_SITE_A_ORIGIN?.trim() || "https://aitreez.com",
      verifyPath: resolveNewApiVerifyPath(env.CODA_SITE_A_VERIFY_PATH),
    },
    {
      id: "siteB" as SiteId,
      label: env.CODA_SITE_B_LABEL?.trim() || tenantLabels.siteB,
      origin: env.CODA_SITE_B_ORIGIN?.trim() ?? "",
      verifyPath: resolveNewApiVerifyPath(env.CODA_SITE_B_VERIFY_PATH),
    },
  ];

  if (siteConfigs.some(item => !item.origin) || siteConfigs[0]!.origin === siteConfigs[1]!.origin) {
    throw new Error("两个站点 Origin 必须配置且不能相同");
  }

  const sites = siteConfigs.map(item => {
    assertHttpsOrLoopbackOrigin(item.origin, `${item.id} Origin`);
    if (item.origin === ssoOrigin) throw new Error("站点 Origin 不能与 CODA_SSO_ORIGIN 相同");
    if (item.origin === gatewayOrigin) throw new Error("站点 Origin 不能与 CODA_GATEWAY_ORIGIN 相同");
    const fetchRequest = createSafeOutboundFetch([item.origin]);
    const loginMode = readSiteLoginMode(item.id, env);
    const partnerConfig = readSitePartnerConfig(item.id, env);
    if (partnerConfig.error) {
      if (loginMode === "partner") throw new Error(partnerConfig.error);
      console.error(`站点伙伴客户端未生效：${partnerConfig.error}`);
    }
    const partnerSigner = partnerConfig.config ? createPartnerSigner(partnerConfig.config) : undefined;
    // 签名器在两种登录方式下都注入：切回 password 后，已有的 `pts_` 会话仍能刷新、退出与读取权益直到过期。
    const siteProvider = createNewApiIdentityProvider({
      baseUrl: item.origin, verifyPath: item.verifyPath, fetchRequest, ...(partnerSigner ? { partnerSigner } : {}),
    });
    const federation = readSiteFederation(item.id, env);
    if (loginMode === "partner" && federation) throw new Error(`${siteEnvPrefixes[item.id]}_LOGIN_MODE=partner 不能与 ${federationEnvPrefixes[item.id]}_* 同时配置`);
    if (loginMode === "partner" && !partnerSigner) throw new Error(`${siteEnvPrefixes[item.id]}_LOGIN_MODE=partner 需要配置伙伴客户端`);
    const identityProvider = loginMode === "partner"
      ? createPartnerSiteProvider({ siteProvider, client: createPartnerClient({ origin: item.origin, signer: partnerSigner!, fetchRequest }) })
      : federation ? createFederatedSiteProvider({ siteProvider, ...federation }) : siteProvider;
    if (identityProvider.issuer !== item.origin) throw new Error("站点 issuer 与 Origin 不一致");
    const models = parseSiteModels(item.id, env[modelEnvKeys[item.id]]);
    return { ...item, identityProvider, models, loginMode, ...(partnerSigner ? { partnerSigner } : {}) };
  });

  const siteMap = new Map<string, TenantId>(sites.map(site => [site.origin, site.id]));
  const codaLabel = env.CODA_CODA_LABEL?.trim() || tenantLabels.coda;

  return {
    ssoOrigin,
    gatewayOrigin,
    codaLabel,
    sites,
    siteMap,
    tenants: [
      { id: "coda" as TenantId, label: codaLabel },
      ...sites.map(site => ({ id: site.id as TenantId, label: site.label })),
    ],
  };
}

export type SsoSites = ReturnType<typeof createSsoSites>;
