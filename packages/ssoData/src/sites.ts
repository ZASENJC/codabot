import { z } from "zod";
import { createNewApiIdentityProvider, resolveNewApiVerifyPath } from "@coda/identity/newApi";
import { createFederatedSiteProvider } from "@coda/identity/federation";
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

// 站点跳转登录只由 SSO 进程配置；网关不读取客户端密钥，仍按会话凭据实时核验站点身份与权益。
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
    const siteProvider = createNewApiIdentityProvider({ baseUrl: item.origin, verifyPath: item.verifyPath, fetchRequest });
    const federation = readSiteFederation(item.id, env);
    const identityProvider = federation ? createFederatedSiteProvider({ siteProvider, ...federation }) : siteProvider;
    if (identityProvider.issuer !== item.origin) throw new Error("站点 issuer 与 Origin 不一致");
    const models = parseSiteModels(item.id, env[modelEnvKeys[item.id]]);
    return { ...item, identityProvider, models };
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
