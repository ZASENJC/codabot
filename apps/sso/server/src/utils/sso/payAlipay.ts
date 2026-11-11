import { createSign, createVerify } from "node:crypto";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { createSafeOutboundFetch } from "@/utils/sso/database";
import type { AlipaySnapshot } from "@/utils/sso/payConfig";
import {
  formatAmountCentsToYuan,
  formatBeijingTime,
  parseYuanToAmountCents,
  queryError,
  type CheckoutInput,
  type CheckoutResult,
  type QueryResult,
  type TradeReport,
} from "@/utils/sso/payShared";

// 支付宝开放平台官方接口：RSA2（SHA256withRSA）签名，电脑网站支付 alipay.trade.page.pay，查单 alipay.trade.query。
export const alipayGateways = {
  production: "https://openapi.alipay.com",
  sandbox: "https://openapi-sandbox.dl.alipaydev.com",
} as const;

function gatewayOrigin(snapshot: AlipaySnapshot): string {
  return snapshot.sandbox ? alipayGateways.sandbox : alipayGateways.production;
}

// 请求签名只剔除 sign；异步通知验签同时剔除 sign 与 sign_type（两者规则不同）。
function signContent(params: Record<string, string>, excluded: readonly string[]): string {
  return Object.keys(params)
    .filter(key => !excluded.includes(key) && params[key] !== undefined && params[key] !== "")
    .sort()
    .map(key => `${key}=${params[key]}`)
    .join("&");
}

function rsa2Sign(content: string, privateKeyPem: string): string {
  return createSign("RSA-SHA256").update(content, "utf8").sign(privateKeyPem, "base64");
}

function rsa2Verify(content: string, signature: string, publicKeyPem: string): boolean {
  if (!/^[A-Za-z0-9+/=]{100,1024}$/.test(signature)) return false;
  try {
    return createVerify("RSA-SHA256").update(content, "utf8").verify(publicKeyPem, signature, "base64");
  } catch {
    return false;
  }
}

function commonParams(snapshot: AlipaySnapshot, method: string): Record<string, string> {
  return {
    app_id: snapshot.appId,
    method,
    format: "JSON",
    charset: "utf-8",
    sign_type: "RSA2",
    timestamp: formatBeijingTime(Date.now()),
    version: "1.0",
  };
}

function signedUrl(snapshot: AlipaySnapshot, params: Record<string, string>): URL {
  const url = new URL("/gateway.do", gatewayOrigin(snapshot));
  for (const key of Object.keys(params).sort()) url.searchParams.set(key, params[key]!);
  url.searchParams.set("sign", rsa2Sign(signContent(params, ["sign"]), snapshot.privateKeyPem));
  return url;
}

// 电脑网站支付：返回跳转到支付宝收银台的签名地址（手机浏览器打开同样可用支付宝登录或扫码付款）。
export function buildAlipayCheckout(snapshot: AlipaySnapshot, input: CheckoutInput): CheckoutResult {
  const params = {
    ...commonParams(snapshot, "alipay.trade.page.pay"),
    notify_url: input.notifyUrl,
    return_url: input.returnUrl,
    biz_content: JSON.stringify({
      out_trade_no: input.orderId,
      total_amount: formatAmountCentsToYuan(input.amountCents),
      subject: input.subject,
      product_code: "FAST_INSTANT_TRADE_PAY",
      time_expire: formatBeijingTime(input.channelExpiresAt.getTime()),
    }),
  };
  return { url: signedUrl(snapshot, params).toString(), providerRef: null };
}

const alipaySummaryKeys = ["app_id", "trade_no", "out_trade_no", "total_amount", "trade_status", "seller_id", "notify_id"];

function summaryOf(source: Record<string, unknown>): Record<string, string> {
  const summary: Record<string, string> = { provider: "alipay" };
  for (const key of alipaySummaryKeys) {
    const value = source[key];
    if (typeof value === "string" && value.length <= 256) summary[key] = value;
  }
  return summary;
}

function reportOf(source: Record<string, unknown>): TradeReport {
  const text = (key: string) => (typeof source[key] === "string" ? (source[key] as string).trim() : "");
  const status = text("trade_status");
  return {
    orderId: text("out_trade_no").toLowerCase(),
    tradeNo: text("trade_no") || null,
    amountCents: parseYuanToAmountCents(text("total_amount")),
    merchantId: text("app_id") || "missing_app_id",
    payType: "alipay",
    success: status === "TRADE_SUCCESS" || status === "TRADE_FINISHED",
    summary: summaryOf(source),
  };
}

// 异步通知：验签内容为除 sign、sign_type 外的参数按键排序拼接（值已由表单解析解码）。
export function verifyAlipayNotify(params: Record<string, string>, snapshot: AlipaySnapshot): TradeReport | null {
  if (!rsa2Verify(signContent(params, ["sign", "sign_type"]), (params.sign ?? "").trim(), snapshot.alipayPublicKeyPem)) return null;
  return reportOf(params);
}

export function alipayNotifySummary(params: Record<string, string>): Record<string, string> {
  return summaryOf(params);
}

// 同步响应验签内容是响应节点的原始 JSON 文本，需按原文截取，不能重新序列化。
function extractSignedNode(raw: string, nodeName: string): string | null {
  const marker = `"${nodeName}":`;
  const start = raw.indexOf(marker);
  const end = raw.lastIndexOf(`,"sign"`);
  if (start < 0 || end <= start) return null;
  return raw.slice(start + marker.length, end).trim();
}

export async function queryAlipayOrder(snapshot: AlipaySnapshot, orderId: string, customFetch?: typeof fetch): Promise<QueryResult> {
  const origin = gatewayOrigin(snapshot);
  const params = { ...commonParams(snapshot, "alipay.trade.query"), biz_content: JSON.stringify({ out_trade_no: orderId }) };
  const response = await (customFetch ?? createSafeOutboundFetch([origin]))(signedUrl(snapshot, params).toString(), {
    method: "GET",
    headers: { Accept: "application/json" },
    redirect: "error",
    signal: AbortSignal.timeout(15000),
  });
  if (!response.ok) {
    await response.body?.cancel();
    throw queryError("支付宝查单失败", "http_status_error", { http_status: String(response.status) });
  }
  const raw = await readResponseTextLimited(response);
  const signedNode = extractSignedNode(raw, "alipay_trade_query_response");
  let parsed: { alipay_trade_query_response?: Record<string, unknown>; sign?: unknown };
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw queryError("支付宝查单响应无效", "invalid_response_schema");
  }
  const node = parsed.alipay_trade_query_response;
  if (!node || typeof node !== "object") throw queryError("支付宝查单响应无效", "invalid_response_schema");
  const code = String(node.code ?? "");
  const subCode = String(node.sub_code ?? "");
  const signature = typeof parsed.sign === "string" ? parsed.sign : "";
  // 与官方 SDK 一致：成功应答必须验签；失败应答带签名时验签，网关级错误（如 APPID 无效）不带签名，只按错误码处理。
  // 未验签的错误应答最多让未付订单过期，不会入账。
  if ((code === "10000" || signature) && (!signedNode || !rsa2Verify(signedNode, signature, snapshot.alipayPublicKeyPem))) {
    throw queryError("支付宝查单响应验签失败", "invalid_response_signature", { code, sub_code: subCode.slice(0, 64) });
  }
  if (code === "40004" && subCode === "ACQ.TRADE_NOT_EXIST") return { kind: "unpaid", reportedOrderId: "" };
  if (code !== "10000") return { kind: "rejected", detail: { code, sub_code: subCode.slice(0, 64) } };
  const report = reportOf({ ...node, app_id: snapshot.appId });
  if (report.success) return { kind: "paid", report };
  return { kind: "unpaid", reportedOrderId: report.orderId };
}
