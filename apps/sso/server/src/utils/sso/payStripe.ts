import { createHmac, timingSafeEqual } from "node:crypto";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { createSafeOutboundFetch } from "@/utils/sso/database";
import type { StripeSnapshot } from "@/utils/sso/payConfig";
import { providerError, queryError, type CheckoutInput, type CheckoutResult, type QueryResult, type TradeReport } from "@/utils/sso/payShared";

// Stripe 官方接口：Checkout Session 托管收银台（人民币计价），Webhook 用 Stripe-Signature（HMAC-SHA256）验签。
export const stripeOrigin = "https://api.stripe.com";
const webhookToleranceSeconds = 300;
// Stripe 要求 Checkout Session 至少 30 分钟后才过期。
export const stripeSessionLifetimeMs = 31 * 60 * 1000;

async function callStripe(
  snapshot: StripeSnapshot,
  method: "GET" | "POST",
  path: string,
  form: URLSearchParams | null,
  customFetch?: typeof fetch,
  idempotencyKey?: string,
): Promise<{ status: number; data: Record<string, unknown> }> {
  const response = await (customFetch ?? createSafeOutboundFetch([stripeOrigin]))(`${stripeOrigin}${path}`, {
    method,
    headers: {
      Accept: "application/json",
      Authorization: `Bearer ${snapshot.secretKey}`,
      ...(form ? { "Content-Type": "application/x-www-form-urlencoded" } : {}),
      ...(idempotencyKey ? { "Idempotency-Key": idempotencyKey } : {}),
    },
    ...(form ? { body: form.toString() } : {}),
    redirect: "error",
    signal: AbortSignal.timeout(15000),
  });
  const text = await readResponseTextLimited(response);
  try {
    return { status: response.status, data: text ? JSON.parse(text) : {} };
  } catch {
    throw queryError("Stripe 应答无法解析", "invalid_response_schema");
  }
}

export async function createStripeCheckout(snapshot: StripeSnapshot, input: CheckoutInput, customFetch?: typeof fetch): Promise<CheckoutResult> {
  const form = new URLSearchParams({
    mode: "payment",
    // 只开银行卡：卡支付同步完成，不会出现订单过期后才到账的异步支付。
    "payment_method_types[0]": "card",
    client_reference_id: input.orderId,
    "metadata[orderId]": input.orderId,
    "payment_intent_data[metadata][orderId]": input.orderId,
    "line_items[0][quantity]": "1",
    "line_items[0][price_data][currency]": "cny",
    "line_items[0][price_data][unit_amount]": input.amountCents.toString(),
    "line_items[0][price_data][product_data][name]": input.subject,
    success_url: input.returnUrl,
    cancel_url: input.returnUrl,
    expires_at: String(Math.floor(input.channelExpiresAt.getTime() / 1000)),
  });
  let result: { status: number; data: Record<string, unknown> };
  try {
    // 同一订单重复下单时 Stripe 按幂等键返回同一个会话，避免出现两个可付款的会话。
    result = await callStripe(snapshot, "POST", "/v1/checkout/sessions", form, customFetch, `coda-order-${input.orderId}`);
  } catch (error) {
    console.error("Stripe 下单失败", (error as Error)?.message);
    throw providerError("Stripe 暂时不可用，请稍后再试", 503);
  }
  const { id, url } = result.data;
  // 启用自定义域名的账号返回商户自己的收银台域名，因此只要求 HTTPS 且不带凭据；应答本身经 TLS 来自 api.stripe.com。
  if (result.status !== 200 || typeof id !== "string" || !/^cs_[A-Za-z0-9_]{1,255}$/.test(id) || !isHttpsCheckoutUrl(url)) {
    const error = result.data.error && typeof result.data.error === "object" ? result.data.error as Record<string, unknown> : {};
    console.error("Stripe 下单被拒绝", result.status, String(error.code ?? error.type ?? ""));
    // 400 多为金额低于 Stripe 最低收款额或账户不支持人民币，提示换用其他方式。
    if (result.status === 400) throw providerError("银行卡暂不支持该金额，请换用其他支付方式", 400);
    throw providerError("Stripe 下单失败，请稍后再试", 502);
  }
  return { url, providerRef: id };
}

function isHttpsCheckoutUrl(value: unknown): value is string {
  if (typeof value !== "string" || value.length > 2048) return false;
  try {
    const parsed = new URL(value);
    return parsed.protocol === "https:" && !parsed.username && !parsed.password;
  } catch {
    return false;
  }
}

function reportOf(session: Record<string, unknown>): TradeReport {
  const text = (key: string) => (typeof session[key] === "string" ? (session[key] as string).trim() : "");
  const amount = session.amount_total;
  const amountCents = typeof amount === "number" && Number.isSafeInteger(amount) && amount > 0 && text("currency").toLowerCase() === "cny" ? BigInt(amount) : null;
  const paymentIntent = typeof session.payment_intent === "string" ? session.payment_intent : "";
  return {
    orderId: text("client_reference_id").toLowerCase(),
    tradeNo: paymentIntent || text("id") || null,
    amountCents,
    // Stripe 没有商户号回传，用 Checkout Session ID 对应订单记录的 providerRef。
    merchantId: text("id") || "missing_session",
    payType: "stripe",
    success: text("payment_status") === "paid",
    summary: {
      provider: "stripe",
      session: text("id").slice(0, 128),
      client_reference_id: text("client_reference_id").slice(0, 64),
      payment_intent: paymentIntent.slice(0, 128),
      payment_status: text("payment_status").slice(0, 32),
      amount_total: amountCents?.toString() ?? "",
      currency: text("currency").slice(0, 8),
    },
  };
}

export function verifyStripeSignature(header: string, rawBody: string, webhookSecret: string): boolean {
  const parts = header.split(",").map(item => item.trim().split("="));
  const timestamp = parts.find(([key]) => key === "t")?.[1] ?? "";
  if (!/^[0-9]{10}$/.test(timestamp) || Math.abs(Date.now() / 1000 - Number(timestamp)) > webhookToleranceSeconds) return false;
  const expected = Buffer.from(createHmac("sha256", webhookSecret).update(`${timestamp}.${rawBody}`, "utf8").digest("hex"), "utf8");
  return parts.some(([key, value]) => {
    if (key !== "v1" || !value || !/^[0-9a-f]{64}$/.test(value)) return false;
    const provided = Buffer.from(value, "utf8");
    return provided.length === expected.length && timingSafeEqual(provided, expected);
  });
}

// 只处理支付完成的两种事件；其他事件验签通过后直接确认收到。
export function readStripeEvent(header: string, rawBody: string, snapshot: StripeSnapshot): { report: TradeReport | null; eventType: string } | null {
  if (!verifyStripeSignature(header, rawBody, snapshot.webhookSecret)) return null;
  let event: Record<string, unknown>;
  try {
    event = JSON.parse(rawBody);
  } catch {
    return null;
  }
  const eventType = typeof event.type === "string" ? event.type.slice(0, 64) : "";
  const session = event.data && typeof event.data === "object" ? (event.data as Record<string, unknown>).object : null;
  if (!session || typeof session !== "object") return { report: null, eventType };
  const handled = eventType === "checkout.session.completed" || eventType === "checkout.session.async_payment_succeeded";
  return { report: handled ? reportOf(session as Record<string, unknown>) : null, eventType };
}

export async function queryStripeSession(snapshot: StripeSnapshot, sessionId: string, customFetch?: typeof fetch): Promise<QueryResult> {
  const { status, data } = await callStripe(snapshot, "GET", `/v1/checkout/sessions/${encodeURIComponent(sessionId)}`, null, customFetch);
  if (status === 404) return { kind: "unpaid", reportedOrderId: "" };
  if (status !== 200) return { kind: "rejected", detail: { http_status: String(status) } };
  const report = reportOf(data);
  if (report.success) return { kind: "paid", report };
  return { kind: "unpaid", reportedOrderId: report.orderId };
}
