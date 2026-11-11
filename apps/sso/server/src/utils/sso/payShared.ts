import { createPrivateKey, createPublicKey, type KeyObject } from "node:crypto";

// 各支付渠道共用的金额、时间与 RSA 密钥工具。
export type PayProvider = "ezpay" | "alipay" | "wechatPay" | "stripe";
export type PayType = "alipay" | "wxpay" | "stripe";

export const maxSupportedAmountCents = 99999999999999n;

export function formatAmountCentsToYuan(amountCents: bigint): string {
  if (amountCents <= 0n || amountCents > maxSupportedAmountCents) {
    throw Object.assign(new Error("订单金额超出支持范围"), { status: 400 });
  }
  const whole = amountCents / 100n;
  const frac = amountCents % 100n;
  return `${whole.toString()}.${frac.toString().padStart(2, "0")}`;
}

export function parseYuanToAmountCents(raw: string): bigint | null {
  const match = /^([0-9]{1,12})(?:\.([0-9]{1,2}))?$/.exec(raw.trim());
  if (!match) return null;
  const cents = BigInt(match[1]!) * 100n + BigInt((match[2] ?? "").padEnd(2, "0"));
  return cents > 0n && cents <= maxSupportedAmountCents ? cents : null;
}

// 支付宝与微信支付都按北京时间（UTC+8）表达时间。
export function formatBeijingTime(ms: number): string {
  return new Date(ms + 8 * 3600_000).toISOString().slice(0, 19).replace("T", " ");
}

export function formatBeijingRfc3339(ms: number): string {
  return `${formatBeijingTime(ms).replace(" ", "T")}+08:00`;
}

function invalidKey(label: string): Error {
  return Object.assign(new Error(`${label}格式无效，需为 2048 位及以上的 RSA 密钥（PEM 或 Base64）`), { status: 400 });
}

function acceptRsa(key: KeyObject, label: string): KeyObject {
  if (key.asymmetricKeyType !== "rsa" || (key.asymmetricKeyDetails?.modulusLength ?? 0) < 2048) throw invalidKey(label);
  return key;
}

// 管理员粘贴的私钥可能是 PKCS#8 / PKCS#1 PEM 或去掉头尾的 Base64；统一转成 PKCS#8 PEM 保存。
export function normalizeRsaPrivateKey(raw: string, label: string): string {
  const text = raw.trim();
  const der = Buffer.from(text.replace(/\s+/g, ""), "base64");
  const attempts: (() => KeyObject)[] = text.includes("-----BEGIN")
    ? [() => createPrivateKey(text)]
    : [
      () => createPrivateKey({ key: der, format: "der", type: "pkcs8" }),
      () => createPrivateKey({ key: der, format: "der", type: "pkcs1" }),
    ];
  for (const attempt of attempts) {
    let key: KeyObject;
    try {
      key = attempt();
    } catch {
      continue;
    }
    return acceptRsa(key, label).export({ type: "pkcs8", format: "pem" }).toString();
  }
  throw invalidKey(label);
}

// 公钥可为 SPKI PEM、PKCS#1 PEM、X.509 证书 PEM 或 SPKI Base64；统一转成 SPKI PEM 保存。
export function normalizeRsaPublicKey(raw: string, label: string): string {
  const text = raw.trim();
  let key: KeyObject;
  try {
    key = text.includes("-----BEGIN")
      ? createPublicKey(text)
      : createPublicKey({ key: Buffer.from(text.replace(/\s+/g, ""), "base64"), format: "der", type: "spki" });
  } catch {
    throw invalidKey(label);
  }
  return acceptRsa(key, label).export({ type: "spki", format: "pem" }).toString();
}

// 按 UTF-8 字节截断（微信支付商品描述最多 127 字节），不截断半个字符。
export function truncateUtf8(text: string, maxBytes: number): string {
  let out = "";
  let bytes = 0;
  for (const char of text) {
    const size = Buffer.byteLength(char, "utf8");
    if (bytes + size > maxBytes) break;
    out += char;
    bytes += size;
  }
  return out;
}

export function providerError(message: string, status = 502): Error {
  return Object.assign(new Error(message), { status });
}

// 查单失败时带上分类，供对账审计记录。
export function queryError(message: string, category: string, detail: Record<string, string> = {}): Error {
  return Object.assign(new Error(message), { category, detail });
}

export type CheckoutInput = {
  orderId: string;
  payType: PayType;
  subject: string;
  amountCents: bigint;
  // 渠道侧关单时间：早于本地订单过期，避免过期边缘付款落到已过期订单。
  channelExpiresAt: Date;
  notifyUrl: string;
  returnUrl: string;
};

// 微信支付 Native 返回二维码内容，其余渠道返回跳转地址；providerRef 记录渠道会话号（Stripe）。
export type CheckoutResult = { url: string; providerRef: string | null };

// 验签或查单后的统一成交报告；merchantId 为收款方标识（pid、app_id、mchid 或 Stripe 账户）。
export type TradeReport = {
  orderId: string;
  tradeNo: string | null;
  amountCents: bigint | null;
  merchantId: string;
  payType: string;
  success: boolean;
  summary: Record<string, string>;
};

export type QueryResult =
  | { kind: "paid"; report: TradeReport }
  | { kind: "unpaid"; reportedOrderId: string }
  | { kind: "rejected"; detail: Record<string, string> };
