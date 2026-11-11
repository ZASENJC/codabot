import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin } from "@/utils/sso/database";
import type { PayProvider } from "@/utils/sso/payShared";

// 收款渠道配置存于 ssoConfig：凭据整体密封，页面只拿到不含密钥的摘要。
export type EzpaySnapshot = { gatewayOrigin: string; pid: string; merchantKey: string };
export type AlipaySnapshot = { appId: string; privateKeyPem: string; alipayPublicKeyPem: string; sandbox: boolean };
export type WechatPaySnapshot = {
  mchId: string;
  appId: string;
  serialNo: string;
  privateKeyPem: string;
  apiV3Key: string;
  publicKeyId: string;
  publicKeyPem: string;
};
export type StripeSnapshot = { secretKey: string; webhookSecret: string };

export type ProviderSnapshots = {
  ezpay: EzpaySnapshot;
  alipay: AlipaySnapshot;
  wechatPay: WechatPaySnapshot;
  stripe: StripeSnapshot;
};

export const payConfigKeys: Record<PayProvider, string> = {
  ezpay: "payEzpay",
  alipay: "payAlipay",
  wechatPay: "payWechat",
  stripe: "payStripe",
};

export const providerLabels: Record<PayProvider, string> = {
  ezpay: "EZpay",
  alipay: "支付宝",
  wechatPay: "微信支付",
  stripe: "Stripe",
};

export function payConfigAad(provider: PayProvider): string {
  return `ssoConfig:${payConfigKeys[provider]}:merchant`;
}

// EZpay 沿用旧结构（gatewayOrigin、pid、keyLast4 平铺）；其余渠道把摘要放在 view 中。
export type StoredProviderConfig = {
  enabled: boolean;
  sealedMerchant: string;
  view?: Record<string, string | boolean>;
  gatewayOrigin?: string;
  pid?: string;
  keyLast4?: string;
};

export type ProviderView = { configured: boolean; enabled: boolean } & Record<string, string | boolean>;

export async function readStoredProviderConfig(
  sql: SsoDatabase["sql"],
  provider: PayProvider,
  lockForUpdate = false,
): Promise<StoredProviderConfig | null> {
  const key = payConfigKeys[provider];
  const rows = (lockForUpdate
    ? await sql`SELECT "value" FROM "ssoConfig" WHERE "key" = ${key} FOR UPDATE`
    : await sql`SELECT "value" FROM "ssoConfig" WHERE "key" = ${key}`) as { value: StoredProviderConfig }[];
  return rows[0]?.value ?? null;
}

export function providerViewOf(provider: PayProvider, stored: StoredProviderConfig | null): ProviderView {
  if (!stored) return { configured: false, enabled: false };
  if (provider === "ezpay") {
    return {
      configured: true,
      enabled: Boolean(stored.enabled),
      gatewayOrigin: stored.gatewayOrigin ?? "",
      pid: stored.pid ?? "",
      keyLast4: stored.keyLast4 ?? "",
    };
  }
  return { ...(stored.view ?? {}), configured: true, enabled: Boolean(stored.enabled) };
}

export async function isProviderEnabled(sql: SsoDatabase["sql"], provider: PayProvider): Promise<boolean> {
  const stored = await readStoredProviderConfig(sql, provider);
  return Boolean(stored?.enabled && stored.sealedMerchant);
}

export function unsealProviderSnapshot<P extends PayProvider>(
  database: SsoDatabase,
  provider: P,
  stored: StoredProviderConfig,
): ProviderSnapshots[P] {
  const snapshot = database.unseal<ProviderSnapshots[P]>(stored.sealedMerchant, payConfigAad(provider));
  if (provider === "ezpay") {
    const ezpay = snapshot as EzpaySnapshot;
    return { ...ezpay, gatewayOrigin: assertHttpsOrLoopbackOrigin(ezpay.gatewayOrigin, "EZpay 网关地址").origin } as ProviderSnapshots[P];
  }
  return snapshot;
}

export async function resolveActiveProvider<P extends PayProvider>(
  database: SsoDatabase,
  sql: SsoDatabase["sql"],
  provider: P,
): Promise<ProviderSnapshots[P]> {
  const stored = await readStoredProviderConfig(sql, provider);
  if (!stored?.enabled || !stored.sealedMerchant) {
    throw Object.assign(new Error(`${providerLabels[provider]}收款暂未开放，请联系管理员`), { status: 503 });
  }
  return unsealProviderSnapshot(database, provider, stored);
}

// 充值选项：快捷金额与自定义金额都按元取整，到账积分 = 金额 × 每元兑换积分。
export type RechargeOptions = {
  customEnabled: boolean;
  customMinYuan: number;
  customMaxYuan: number;
  presetYuan: number[];
};

export const defaultRechargeOptions: RechargeOptions = {
  customEnabled: false,
  customMinYuan: 1,
  customMaxYuan: 10000,
  presetYuan: [],
};

export const maxRechargeYuan = 10_000_000;

function isYuan(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= maxRechargeYuan;
}

export async function readRechargeOptions(sql: SsoDatabase["sql"]): Promise<RechargeOptions> {
  const rows = await sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'rechargeOptions'` as { value: Partial<RechargeOptions> }[];
  const raw = rows[0]?.value ?? {};
  const customMinYuan = isYuan(raw.customMinYuan) ? raw.customMinYuan : defaultRechargeOptions.customMinYuan;
  const customMaxYuan = isYuan(raw.customMaxYuan) && raw.customMaxYuan >= customMinYuan ? raw.customMaxYuan : Math.max(customMinYuan, defaultRechargeOptions.customMaxYuan);
  const presetYuan = Array.isArray(raw.presetYuan) ? [...new Set(raw.presetYuan.filter(isYuan))].sort((a, b) => a - b) : [];
  return { customEnabled: raw.customEnabled === true, customMinYuan, customMaxYuan, presetYuan };
}

export async function readPointsRules(sql: SsoDatabase["sql"]): Promise<{ pointsPerYuan: bigint; expiryDays: number | null }> {
  const rows = await sql`SELECT "value" FROM "ssoConfig" WHERE "key" = 'points'` as { value: { pointsPerYuan?: unknown; expiryDays?: unknown } }[];
  const value = rows[0]?.value ?? {};
  const rawRate = String(value.pointsPerYuan ?? "1");
  const pointsPerYuan = /^[0-9]{1,19}$/.test(rawRate) && BigInt(rawRate) > 0n ? BigInt(rawRate) : 1n;
  const rawExpiry = typeof value.expiryDays === "string" && /^[0-9]+$/.test(value.expiryDays) ? Number(value.expiryDays) : value.expiryDays;
  const expiryDays = typeof rawExpiry === "number" && Number.isInteger(rawExpiry) && rawExpiry >= 1 && rawExpiry <= 3650 ? rawExpiry : null;
  return { pointsPerYuan, expiryDays };
}
