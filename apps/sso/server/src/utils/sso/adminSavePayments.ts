import { z } from "zod";
import type { SsoDatabase } from "@/utils/sso/database";
import type { AdminSaveInput } from "@/utils/sso/adminContext";
import { writeAudit } from "@/utils/sso/adminActor";
import {
  maxRechargeYuan,
  payConfigAad,
  payConfigKeys,
  providerLabels,
  providerViewOf,
  readRechargeOptions,
  readStoredProviderConfig,
  unsealProviderSnapshot,
  type AlipaySnapshot,
  type ProviderSnapshots,
  type StoredProviderConfig,
  type StripeSnapshot,
  type WechatPaySnapshot,
} from "@/utils/sso/payConfig";
import { normalizeRsaPrivateKey, normalizeRsaPublicKey, type PayProvider } from "@/utils/sso/payShared";

// 充值选项与支付宝、微信支付、Stripe 官方接口凭据的管理写入；凭据整体密封，留空表示沿用已保存的值。
const yuanSchema = z.number().int("金额必须为整数元").min(1, "金额至少 1 元").max(maxRechargeYuan, "金额超出上限");

export const rechargeOptionsSaveSchema = z.strictObject({
  customEnabled: z.boolean(),
  customMinYuan: yuanSchema,
  customMaxYuan: yuanSchema,
  presetYuan: z.array(yuanSchema).max(12, "快捷金额最多 12 个"),
}).refine(v => v.customMaxYuan >= v.customMinYuan, "自定义金额上限不能小于下限");

const secretText = (label: string, max = 8192) => z.string().max(max, `${label}过长`).optional();

export const alipaySaveSchema = z.strictObject({
  enabled: z.boolean(),
  sandbox: z.boolean(),
  appId: z.string().trim().regex(/^[0-9]{16}$/, "支付宝 APPID 应为 16 位数字"),
  privateKey: secretText("应用私钥"),
  alipayPublicKey: secretText("支付宝公钥"),
});

export const wechatPaySaveSchema = z.strictObject({
  enabled: z.boolean(),
  mchId: z.string().trim().regex(/^[0-9]{8,12}$/, "微信支付商户号应为 8–12 位数字"),
  appId: z.string().trim().regex(/^wx[0-9a-f]{16}$/, "AppID 格式应为 wx 开头的 18 位"),
  serialNo: z.string().trim().regex(/^[0-9A-Fa-f]{8,64}$/, "商户证书序列号格式无效").transform(v => v.toUpperCase()),
  privateKey: secretText("商户 API 私钥"),
  apiV3Key: z.string().max(64).optional(),
  // 微信支付公钥模式填 PUB_KEY_ID_…；仍用平台证书的商户填平台证书序列号，下方粘贴平台证书。
  publicKeyId: z.string().trim()
    .regex(/^(PUB_KEY_ID_[0-9A-Za-z]{8,64}|[0-9A-Fa-f]{8,64})$/, "请填写 PUB_KEY_ID_ 开头的公钥 ID，或平台证书序列号")
    .transform(v => (v.startsWith("PUB_KEY_ID_") ? v : v.toUpperCase())),
  publicKey: secretText("微信支付公钥或平台证书"),
});

export const stripeSaveSchema = z.strictObject({
  enabled: z.boolean(),
  secretKey: z.string().max(256).optional(),
  webhookSecret: z.string().max(256).optional(),
});

function badRequest(message: string): Error {
  return Object.assign(new Error(message), { status: 400 });
}

function pick(next: string | undefined, prev: string | undefined, missingMessage: string): string {
  const value = next?.trim();
  if (value) return value;
  if (prev) return prev;
  throw badRequest(missingMessage);
}

function last4(value: string): string {
  return value.slice(-4);
}

export function createAdminSavePayments(database: SsoDatabase) {
  async function saveRechargeOptions(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = rechargeOptionsSaveSchema.parse(rawInput);
    const before = await readRechargeOptions(tx);
    const value = { ...input, presetYuan: [...new Set(input.presetYuan)].sort((a, b) => a - b) };
    await tx`
      INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
      VALUES ('rechargeOptions', ${value}::jsonb, now())
      ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
    `;
    await writeAudit(tx, { actorId, targetType: "ssoConfig", targetId: "rechargeOptions", beforeSummary: before, afterSummary: value, ip });
    return value;
  }

  async function lockProvider(tx: SsoDatabase["sql"], provider: PayProvider) {
    await tx`SELECT pg_advisory_xact_lock(hashtext(${`ssoConfig:${payConfigKeys[provider]}`}))`;
    const stored = await readStoredProviderConfig(tx, provider, true);
    const previous = stored?.sealedMerchant ? unsealProviderSnapshot(database, provider, stored) : null;
    return { stored, previous };
  }

  async function persist<P extends PayProvider>(
    tx: SsoDatabase["sql"],
    provider: P,
    input: { enabled: boolean; snapshot: ProviderSnapshots[P]; view: Record<string, string | boolean> },
    before: StoredProviderConfig | null,
    audit: { actorId: string; ip: string },
  ) {
    const value: StoredProviderConfig = {
      enabled: input.enabled,
      sealedMerchant: database.seal(input.snapshot, payConfigAad(provider)),
      view: input.view,
    };
    await tx`
      INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
      VALUES (${payConfigKeys[provider]}, ${value}::jsonb, now())
      ON CONFLICT ("key") DO UPDATE SET "value" = EXCLUDED."value", "updatedAt" = now()
    `;
    const afterSummary = providerViewOf(provider, value);
    await writeAudit(tx, {
      actorId: audit.actorId,
      targetType: "ssoConfig",
      targetId: payConfigKeys[provider],
      beforeSummary: before ? providerViewOf(provider, before) : null,
      afterSummary,
      ip: audit.ip,
    });
    return afterSummary;
  }

  async function saveAlipay(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = alipaySaveSchema.parse(rawInput);
    const { stored, previous } = await lockProvider(tx, "alipay");
    const prev = previous as AlipaySnapshot | null;
    // 更换 APPID 时应用私钥与支付宝公钥都要重新提供，避免新应用沿用旧应用的密钥。
    const sameApp = prev?.appId === input.appId;
    const privateKeyPem = input.privateKey?.trim()
      ? normalizeRsaPrivateKey(input.privateKey, "应用私钥")
      : pick(undefined, sameApp ? prev?.privateKeyPem : undefined, "首次配置或更换 APPID 时必须提供应用私钥");
    const alipayPublicKeyPem = input.alipayPublicKey?.trim()
      ? normalizeRsaPublicKey(input.alipayPublicKey, "支付宝公钥")
      : pick(undefined, sameApp ? prev?.alipayPublicKeyPem : undefined, "首次配置或更换 APPID 时必须提供支付宝公钥");
    return persist(tx, "alipay", {
      enabled: input.enabled,
      snapshot: { appId: input.appId, privateKeyPem, alipayPublicKeyPem, sandbox: input.sandbox },
      view: { appId: input.appId, sandbox: input.sandbox, privateKeySet: true, publicKeySet: true },
    }, stored, { actorId, ip });
  }

  async function saveWechatPay(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = wechatPaySaveSchema.parse(rawInput);
    const { stored, previous } = await lockProvider(tx, "wechatPay");
    const prev = previous as WechatPaySnapshot | null;
    const sameMerchant = prev?.mchId === input.mchId;
    const privateKeyPem = input.privateKey?.trim()
      ? normalizeRsaPrivateKey(input.privateKey, "商户 API 私钥")
      : pick(undefined, sameMerchant && prev?.serialNo === input.serialNo ? prev.privateKeyPem : undefined, "首次配置、更换商户号或证书序列号时必须提供商户 API 私钥");
    const rawApiV3Key = input.apiV3Key?.trim() ?? "";
    if (rawApiV3Key && Buffer.byteLength(rawApiV3Key, "utf8") !== 32) throw badRequest("APIv3 密钥必须是 32 个字符");
    const apiV3Key = pick(rawApiV3Key || undefined, sameMerchant ? prev?.apiV3Key : undefined, "首次配置或更换商户号时必须提供 APIv3 密钥");
    const publicKeyPem = input.publicKey?.trim()
      ? normalizeRsaPublicKey(input.publicKey, "微信支付公钥或平台证书")
      : pick(undefined, sameMerchant && prev?.publicKeyId === input.publicKeyId ? prev.publicKeyPem : undefined, "首次配置、更换商户号或公钥 ID 时必须提供微信支付公钥");
    const snapshot: WechatPaySnapshot = {
      mchId: input.mchId,
      appId: input.appId,
      serialNo: input.serialNo,
      privateKeyPem,
      apiV3Key,
      publicKeyId: input.publicKeyId,
      publicKeyPem,
    };
    return persist(tx, "wechatPay", {
      enabled: input.enabled,
      snapshot,
      view: { mchId: input.mchId, appId: input.appId, serialNo: input.serialNo, publicKeyId: input.publicKeyId, apiV3KeyLast4: last4(apiV3Key) },
    }, stored, { actorId, ip });
  }

  async function saveStripe(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = stripeSaveSchema.parse(rawInput);
    const { stored, previous } = await lockProvider(tx, "stripe");
    const prev = previous as StripeSnapshot | null;
    const secretKey = pick(input.secretKey, prev?.secretKey, "首次配置必须提供 Stripe Secret Key");
    if (!/^(sk|rk)_(live|test)_[A-Za-z0-9]{10,200}$/.test(secretKey)) throw badRequest("Stripe Secret Key 格式无效（应以 sk_ 或 rk_ 开头）");
    const webhookSecret = pick(input.webhookSecret, prev?.webhookSecret, "首次配置必须提供 Webhook 签名密钥");
    if (!/^whsec_[A-Za-z0-9+/=]{16,200}$/.test(webhookSecret)) throw badRequest("Webhook 签名密钥格式无效（应以 whsec_ 开头）");
    return persist(tx, "stripe", {
      enabled: input.enabled,
      snapshot: { secretKey, webhookSecret },
      view: { mode: secretKey.includes("_live_") ? "live" : "test", secretKeyLast4: last4(secretKey), webhookSecretLast4: last4(webhookSecret) },
    }, stored, { actorId, ip });
  }

  return { saveRechargeOptions, saveAlipay, saveWechatPay, saveStripe, providerLabels };
}
