import { createDecipheriv, createSign, createVerify, randomBytes } from "node:crypto";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { createSafeOutboundFetch } from "@/utils/sso/database";
import type { WechatPaySnapshot } from "@/utils/sso/payConfig";
import {
  formatBeijingRfc3339,
  providerError,
  queryError,
  truncateUtf8,
  type CheckoutInput,
  type CheckoutResult,
  type QueryResult,
  type TradeReport,
} from "@/utils/sso/payShared";

// 微信支付 APIv3 官方接口：Native 下单返回二维码内容，SHA256withRSA 请求签名，微信支付公钥验签应答与回调，AES-256-GCM 解密回调资源。
export const wechatPayOrigin = "https://api.mch.weixin.qq.com";
const timestampToleranceSeconds = 300;

function wechatFetch(customFetch?: typeof fetch): typeof fetch {
  return customFetch ?? createSafeOutboundFetch([wechatPayOrigin]);
}

function authorization(snapshot: WechatPaySnapshot, method: string, pathWithQuery: string, body: string): string {
  const timestamp = String(Math.floor(Date.now() / 1000));
  const nonce = randomBytes(16).toString("hex");
  const message = `${method}\n${pathWithQuery}\n${timestamp}\n${nonce}\n${body}\n`;
  const signature = createSign("RSA-SHA256").update(message, "utf8").sign(snapshot.privateKeyPem, "base64");
  return `WECHATPAY2-SHA256-RSA2048 mchid="${snapshot.mchId}",nonce_str="${nonce}",signature="${signature}",timestamp="${timestamp}",serial_no="${snapshot.serialNo}"`;
}

// 应答与回调共用的验签：时间戳 5 分钟内、公钥 ID 一致、签名串为「时间戳\n随机串\n原始报文\n」。
// ACT: 只信任当前配置的一把公钥；平台证书迁移到微信支付公钥期间，用另一把密钥签名的回调会被拒绝并由微信支付重发，
// 订单仍由定时对账查单补单（查单请求声明了公钥 ID）。需要同时信任两把密钥时，按 Wechatpay-Serial 选择公钥。
export function verifyWechatSignature(headers: Headers, body: string, snapshot: WechatPaySnapshot): boolean {
  const timestamp = headers.get("wechatpay-timestamp") ?? "";
  const nonce = headers.get("wechatpay-nonce") ?? "";
  const signature = headers.get("wechatpay-signature") ?? "";
  const serial = headers.get("wechatpay-serial") ?? "";
  if (!/^[0-9]{10}$/.test(timestamp) || !nonce || nonce.length > 64 || !signature || signature.length > 1024) return false;
  if (Math.abs(Date.now() / 1000 - Number(timestamp)) > timestampToleranceSeconds) return false;
  if (serial !== snapshot.publicKeyId) return false;
  try {
    return createVerify("RSA-SHA256").update(`${timestamp}\n${nonce}\n${body}\n`, "utf8").verify(snapshot.publicKeyPem, signature, "base64");
  } catch {
    return false;
  }
}

async function callWechat(
  snapshot: WechatPaySnapshot,
  method: "GET" | "POST",
  pathWithQuery: string,
  body: string,
  customFetch?: typeof fetch,
): Promise<{ status: number; data: Record<string, unknown> }> {
  const response = await wechatFetch(customFetch)(`${wechatPayOrigin}${pathWithQuery}`, {
    method,
    headers: {
      Accept: "application/json",
      Authorization: authorization(snapshot, method, pathWithQuery, body),
      "User-Agent": "CodaSso/1.0",
      // 声明可用于验签的公钥 ID（或平台证书序列号），切换期间微信支付据此选择应答签名的密钥。
      "Wechatpay-Serial": snapshot.publicKeyId,
      ...(body ? { "Content-Type": "application/json" } : {}),
    },
    ...(body ? { body } : {}),
    redirect: "error",
    signal: AbortSignal.timeout(15000),
  });
  const text = await readResponseTextLimited(response);
  // 2xx 应答必须验签，防止被冒充的成功结果入账；错误应答只读错误码。
  if (response.ok && !verifyWechatSignature(response.headers, text, snapshot)) {
    throw queryError("微信支付应答验签失败", "invalid_response_signature");
  }
  let data: Record<string, unknown> = {};
  try {
    data = text ? JSON.parse(text) : {};
  } catch {
    throw queryError("微信支付应答无法解析", "invalid_response_schema");
  }
  return { status: response.status, data };
}

export async function createWechatNativeOrder(snapshot: WechatPaySnapshot, input: CheckoutInput, customFetch?: typeof fetch): Promise<CheckoutResult> {
  const body = JSON.stringify({
    appid: snapshot.appId,
    mchid: snapshot.mchId,
    description: truncateUtf8(input.subject, 127),
    out_trade_no: input.orderId,
    time_expire: formatBeijingRfc3339(input.channelExpiresAt.getTime()),
    notify_url: input.notifyUrl,
    amount: { total: Number(input.amountCents), currency: "CNY" },
  });
  let result: { status: number; data: Record<string, unknown> };
  try {
    result = await callWechat(snapshot, "POST", "/v3/pay/transactions/native", body, customFetch);
  } catch (error) {
    console.error("微信支付下单失败", (error as Error)?.message);
    throw providerError("微信支付暂时不可用，请稍后再试", 503);
  }
  const codeUrl = result.data.code_url;
  if (result.status !== 200 || typeof codeUrl !== "string" || !/^weixin:\/\/[A-Za-z0-9/?=&._%-]{1,256}$/.test(codeUrl)) {
    console.error("微信支付下单被拒绝", result.status, String(result.data.code ?? ""));
    throw providerError("微信支付下单失败，请稍后再试", 502);
  }
  return { url: codeUrl, providerRef: null };
}

function reportOf(transaction: Record<string, unknown>): TradeReport {
  const text = (key: string) => (typeof transaction[key] === "string" ? (transaction[key] as string).trim() : "");
  const amount = transaction.amount && typeof transaction.amount === "object" ? transaction.amount as Record<string, unknown> : {};
  const total = typeof amount.total === "number" && Number.isSafeInteger(amount.total) && amount.total > 0 ? BigInt(amount.total) : null;
  const currencyOk = amount.currency === undefined || amount.currency === "CNY";
  return {
    orderId: text("out_trade_no").toLowerCase(),
    tradeNo: text("transaction_id") || null,
    amountCents: currencyOk ? total : null,
    merchantId: text("mchid") || "missing_mchid",
    payType: "wxpay",
    success: text("trade_state") === "SUCCESS",
    summary: {
      provider: "wechatPay",
      mchid: text("mchid").slice(0, 64),
      appid: text("appid").slice(0, 64),
      out_trade_no: text("out_trade_no").slice(0, 64),
      transaction_id: text("transaction_id").slice(0, 64),
      trade_state: text("trade_state").slice(0, 32),
      total: total?.toString() ?? "",
    },
  };
}

function decryptResource(resource: Record<string, unknown>, apiV3Key: string): Record<string, unknown> | null {
  const { algorithm, ciphertext, nonce, associated_data: associatedData } = resource;
  if (algorithm !== "AEAD_AES_256_GCM" || typeof ciphertext !== "string" || typeof nonce !== "string") return null;
  try {
    const raw = Buffer.from(ciphertext, "base64");
    if (raw.length <= 16) return null;
    const decipher = createDecipheriv("aes-256-gcm", Buffer.from(apiV3Key, "utf8"), Buffer.from(nonce, "utf8"));
    decipher.setAuthTag(raw.subarray(raw.length - 16));
    if (typeof associatedData === "string") decipher.setAAD(Buffer.from(associatedData, "utf8"));
    const plain = Buffer.concat([decipher.update(raw.subarray(0, raw.length - 16)), decipher.final()]).toString("utf8");
    const parsed = JSON.parse(plain);
    return parsed && typeof parsed === "object" ? parsed : null;
  } catch {
    return null;
  }
}

// 回调：先验签，再解密交易资源；验签或解密失败返回 null。
export function readWechatNotify(headers: Headers, rawBody: string, snapshot: WechatPaySnapshot): { report: TradeReport | null; eventType: string } | null {
  if (!verifyWechatSignature(headers, rawBody, snapshot)) return null;
  let event: Record<string, unknown>;
  try {
    event = JSON.parse(rawBody);
  } catch {
    return null;
  }
  const eventType = typeof event.event_type === "string" ? event.event_type.slice(0, 64) : "";
  if (!event.resource || typeof event.resource !== "object") return null;
  const transaction = decryptResource(event.resource as Record<string, unknown>, snapshot.apiV3Key);
  if (!transaction) return null;
  return { report: eventType === "TRANSACTION.SUCCESS" ? reportOf(transaction) : null, eventType };
}

export async function queryWechatOrder(snapshot: WechatPaySnapshot, orderId: string, customFetch?: typeof fetch): Promise<QueryResult> {
  const path = `/v3/pay/transactions/out-trade-no/${encodeURIComponent(orderId)}?mchid=${encodeURIComponent(snapshot.mchId)}`;
  const { status, data } = await callWechat(snapshot, "GET", path, "", customFetch);
  if (status === 404 && data.code === "ORDER_NOT_EXIST") return { kind: "unpaid", reportedOrderId: "" };
  if (status !== 200) return { kind: "rejected", detail: { http_status: String(status), code: String(data.code ?? "").slice(0, 64) } };
  const report = reportOf(data);
  if (report.success) return { kind: "paid", report };
  return { kind: "unpaid", reportedOrderId: report.orderId };
}
