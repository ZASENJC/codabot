import { createHash, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { assertHttpsOrLoopbackOrigin, createSafeOutboundFetch } from "@/utils/sso/database";
import type { EzpaySnapshot } from "@/utils/sso/payConfig";
import { formatAmountCentsToYuan, parseYuanToAmountCents, type CheckoutInput, type QueryResult, type TradeReport } from "@/utils/sso/payShared";

// 易支付（EZpay）协议：MD5 签名，跳转 submit.php 收银台，api.php 查单。
export function computeEzpayMd5Sign(params: Record<string, string>, merchantKey: string): string {
  const pairs = Object.keys(params)
    .filter(key => key !== "sign" && key !== "sign_type" && params[key] !== undefined && params[key] !== "")
    .sort()
    .map(key => `${key}=${params[key]}`);
  return createHash("md5").update(`${pairs.join("&")}${merchantKey}`, "utf8").digest("hex");
}

export function verifyEzpayMd5Sign(params: Record<string, string>, merchantKey: string): boolean {
  const provided = (params.sign ?? "").trim().toLowerCase();
  if (!/^[0-9a-f]{32}$/.test(provided)) return false;
  const a = Buffer.from(provided, "utf8");
  const b = Buffer.from(computeEzpayMd5Sign(params, merchantKey).toLowerCase(), "utf8");
  return a.length === b.length && timingSafeEqual(a, b);
}

export function ezpaySummary(params: Record<string, string>): Record<string, string> {
  const summary: Record<string, string> = {};
  for (const key of ["pid", "trade_no", "out_trade_no", "type", "name", "money", "trade_status", "sign_type"]) {
    const value = params[key];
    if (typeof value === "string" && value.length <= 256) summary[key] = value;
  }
  return summary;
}

export function buildEzpayCheckout(snapshot: EzpaySnapshot, input: CheckoutInput): string {
  const unsigned: Record<string, string> = {
    pid: snapshot.pid,
    type: input.payType,
    out_trade_no: input.orderId,
    notify_url: input.notifyUrl,
    return_url: input.returnUrl,
    name: input.subject,
    money: formatAmountCentsToYuan(input.amountCents),
  };
  const submitUrl = new URL("/submit.php", snapshot.gatewayOrigin);
  for (const key of Object.keys(unsigned).sort()) submitUrl.searchParams.set(key, unsigned[key]!);
  submitUrl.searchParams.set("sign", computeEzpayMd5Sign(unsigned, snapshot.merchantKey));
  submitUrl.searchParams.set("sign_type", "MD5");
  return submitUrl.toString();
}

// 签名已核对后的通知转为统一的成交报告。
export function ezpayReport(params: Record<string, string>): TradeReport {
  return {
    orderId: (params.out_trade_no ?? "").trim().toLowerCase(),
    tradeNo: (params.trade_no ?? "").trim() || null,
    amountCents: parseYuanToAmountCents(params.money ?? ""),
    merchantId: (params.pid ?? "").trim() || "missing_pid",
    payType: (params.type ?? "").trim(),
    success: (params.trade_status ?? "").trim() === "TRADE_SUCCESS",
    summary: ezpaySummary(params),
  };
}

const ezpayOrderQuerySchema = z.object({
  code: z.union([z.number(), z.string()]).transform(v => Number(v)),
  msg: z.string().optional(),
  trade_no: z.string().min(1).max(128).optional(),
  out_trade_no: z.string().min(1).max(64).optional(),
  type: z.string().min(1).max(32).optional(),
  pid: z.union([z.string(), z.number()]).transform(v => String(v)).optional(),
  money: z.string().max(32).optional(),
  status: z.union([z.number(), z.string()]).transform(v => Number(v)).optional(),
});

export async function queryEzpayOrder(snapshot: EzpaySnapshot, orderId: string, customFetch?: typeof fetch): Promise<QueryResult> {
  const origin = assertHttpsOrLoopbackOrigin(snapshot.gatewayOrigin, "EZpay 网关地址").origin;
  const queryUrl = new URL("/api.php", origin);
  queryUrl.searchParams.set("act", "order");
  queryUrl.searchParams.set("pid", snapshot.pid);
  queryUrl.searchParams.set("key", snapshot.merchantKey);
  queryUrl.searchParams.set("out_trade_no", orderId);
  const response = await (customFetch ?? createSafeOutboundFetch([origin]))(queryUrl.toString(), {
    method: "GET",
    headers: { Accept: "application/json" },
    redirect: "error",
    signal: AbortSignal.timeout(15000),
  });
  if (!response.ok) {
    await response.body?.cancel();
    throw Object.assign(new Error("EZpay 查单失败"), { category: "http_status_error", detail: { http_status: String(response.status) } });
  }
  const parsed = ezpayOrderQuerySchema.safeParse(JSON.parse(await readResponseTextLimited(response)));
  if (!parsed.success) throw Object.assign(new Error("EZpay 查单响应无效"), { category: "invalid_response_schema" });
  const data = parsed.data;
  const reportedOrderId = (data.out_trade_no ?? "").trim().toLowerCase();
  if (data.code === 1 && data.status === 1) {
    return {
      kind: "paid",
      report: ezpayReport({
        pid: (data.pid ?? "").trim(),
        trade_no: (data.trade_no ?? "").trim(),
        out_trade_no: reportedOrderId,
        type: (data.type ?? "").trim() || "missing_type",
        money: (data.money ?? "").trim(),
        trade_status: "TRADE_SUCCESS",
      }),
    };
  }
  if ((data.code === 1 && data.status === 0) || (data.code === -1 && data.status === undefined)) {
    return { kind: "unpaid", reportedOrderId };
  }
  return { kind: "rejected", detail: { code: String(data.code), status: data.status !== undefined ? String(data.status) : "missing" } };
}
