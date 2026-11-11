import { randomUUID } from "node:crypto";
import { z } from "zod";
import { quotaPerPoint } from "@coda/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import {
  isProviderEnabled,
  providerLabels,
  readPointsRules,
  readRechargeOptions,
  readStoredProviderConfig,
  resolveActiveProvider,
  unsealProviderSnapshot,
  type ProviderSnapshots,
} from "@/utils/sso/payConfig";
import { buildEzpayCheckout, ezpayReport, ezpaySummary, queryEzpayOrder, verifyEzpayMd5Sign } from "@/utils/sso/payEzpay";
import { alipayNotifySummary, buildAlipayCheckout, queryAlipayOrder, verifyAlipayNotify } from "@/utils/sso/payAlipay";
import { createWechatNativeOrder, queryWechatOrder, readWechatNotify } from "@/utils/sso/payWechat";
import { createStripeCheckout, queryStripeSession, readStripeEvent, stripeSessionLifetimeMs } from "@/utils/sso/payStripe";
import { maxSupportedAmountCents, type CheckoutResult, type PayProvider, type PayType, type QueryResult, type TradeReport } from "@/utils/sso/payShared";

export { computeEzpayMd5Sign, verifyEzpayMd5Sign } from "@/utils/sso/payEzpay";
export { formatAmountCentsToYuan, parseYuanToAmountCents } from "@/utils/sso/payShared";
export type { EzpaySnapshot as EzpayMerchantSnapshot } from "@/utils/sso/payConfig";

export type RechargePackageView = {
  id: string;
  name: string;
  amountCents: string;
  points: string;
  bonusPoints: string;
  totalPoints: string;
  sortOrder: number;
  expiryDays: number | null;
};

export type PayMethodView = { payType: PayType; provider: PayProvider; checkout: "redirect" | "qrCode" };

export type RechargeOptionsView = {
  methods: PayMethodView[];
  pointsPerYuan: string;
  expiryDays: number | null;
  presetYuan: number[];
  customEnabled: boolean;
  customMinYuan: number;
  customMaxYuan: number;
};

export type SsoOrderView = {
  id: string;
  packageId: string | null;
  amountCents: string;
  points: string;
  expiryDays: number | null;
  payType: PayType;
  provider: PayProvider;
  state: "pending" | "paid" | "expired" | "disputed";
  channelTradeNo: string | null;
  expiresAt: string;
  paidAt: string | null;
  createdAt: string;
};

export type SsoCheckout = { order: SsoOrderView; checkoutUrl: string; checkoutKind: "redirect" | "qrCode" };

const orderExpiryMs = 5 * 60 * 1000;
// 官方渠道在渠道侧按订单过期时间关单；本地再多等一段时间才把未付订单标为过期，避免边缘付款的通知晚到。
const officialExpiryGraceMs = 2 * 60 * 1000;
// 渠道下单的创建期限：远长于出站请求的 15 秒超时。超过期限仍没有收银台地址的订单视为创建中断，可以安全作废并释放请求键。
const creationDeadlineMs = 60 * 1000;
const reconcileIntervalMs = 60 * 1000;
const reconcileMinAgeSeconds = 30;
const reconcileBatchSize = 25;
const maxPendingOrdersPerUser = 5;
const maxPostgresBigInt = 9223372036854775807n;

const payTypeSchema = z.enum(["alipay", "wxpay", "stripe"]);
const orderIdSchema = z.string().regex(/^[0-9a-f]{32}$/, "订单号格式无效");
const requestIdSchema = z.string().trim().uuid("requestId 必须是合法的 UUID").transform(v => v.toLowerCase());
const packageIdSchema = z.string().trim().uuid("套餐 ID 必须是合法的 UUID").transform(v => v.toLowerCase());
const tradeNoSchema = z.string().trim().min(1).max(128).regex(/^[\w.:-]+$/);

const orderColumns = `"id", "packageId", "amountCents"::text AS "amountCents", "points"::text AS "points",
  "expiryDays", "payType", "provider", "state", "channelTradeNo", "expiresAt", "paidAt", "createdAt"`;

type OrderRow = {
  id: string;
  packageId: string | null;
  amountCents: string;
  points: string;
  expiryDays: number | null;
  payType: string;
  provider: string;
  state: string;
  channelTradeNo: string | null;
  expiresAt: Date;
  paidAt: Date | null;
  createdAt: Date;
};

export type CreateOrderInput = { payType: PayType; requestId: string; packageId?: string; amountYuan?: number };

function checkoutKindOf(provider: PayProvider): "redirect" | "qrCode" {
  return provider === "wechatPay" ? "qrCode" : "redirect";
}

function graceMsOf(provider: string): number {
  return provider === "ezpay" ? 0 : officialExpiryGraceMs;
}

export function createSsoPayments({
  database,
  ssoOrigin,
  customFetch,
}: {
  database: SsoDatabase;
  ssoOrigin: string;
  customFetch?: typeof fetch;
}) {
  const originUrl = assertHttpsOrLoopbackOrigin(ssoOrigin, "CODA_SSO_ORIGIN");
  const notifyUrls: Record<PayProvider, string> = {
    ezpay: `${originUrl.origin}/api/sso/pay/ezpay/notify`,
    alipay: `${originUrl.origin}/api/sso/pay/alipay/notify`,
    wechatPay: `${originUrl.origin}/api/sso/pay/wechat/notify`,
    stripe: `${originUrl.origin}/api/sso/pay/stripe/webhook`,
  };
  let activeReconcilePromise: Promise<unknown> | null = null;
  let stopped = false;

  function orderMerchantAad(orderId: string, userId: string): string {
    return `orderMerchant:${orderId}:${userId}`;
  }

  // 支付宝、微信支付优先走已启用的官方接口，否则回落到已启用的 EZpay；Stripe 只有官方接口。
  async function resolveProviderFor(sql: SsoDatabase["sql"], payType: PayType): Promise<PayProvider | null> {
    if (payType === "stripe") return (await isProviderEnabled(sql, "stripe")) ? "stripe" : null;
    const official: PayProvider = payType === "alipay" ? "alipay" : "wechatPay";
    if (await isProviderEnabled(sql, official)) return official;
    return (await isProviderEnabled(sql, "ezpay")) ? "ezpay" : null;
  }

  async function listPayMethods(sql: SsoDatabase["sql"] = database.sql): Promise<PayMethodView[]> {
    const methods: PayMethodView[] = [];
    for (const payType of ["alipay", "wxpay", "stripe"] as const) {
      const provider = await resolveProviderFor(sql, payType);
      if (provider) methods.push({ payType, provider, checkout: checkoutKindOf(provider) });
    }
    return methods;
  }

  async function readOptions(): Promise<RechargeOptionsView> {
    const [methods, rules, options] = await Promise.all([listPayMethods(), readPointsRules(database.sql), readRechargeOptions(database.sql)]);
    return {
      methods,
      pointsPerYuan: rules.pointsPerYuan.toString(),
      expiryDays: rules.expiryDays,
      presetYuan: options.presetYuan,
      customEnabled: options.customEnabled,
      customMinYuan: options.customMinYuan,
      customMaxYuan: options.customMaxYuan,
    };
  }

  async function listPackages(): Promise<RechargePackageView[]> {
    const [rows, rules] = await Promise.all([
      database.sql`
        SELECT "id", "name", "amountCents"::text AS "amountCents", "points"::text AS "points",
               "bonusPoints"::text AS "bonusPoints", "sortOrder"
        FROM "rechargePackages"
        WHERE "enabled" = true
        ORDER BY "sortOrder" ASC, "amountCents" ASC, "id" ASC
      ` as Promise<{ id: string; name: string; amountCents: string; points: string; bonusPoints: string; sortOrder: number }[]>,
      readPointsRules(database.sql),
    ]);
    return rows.map(row => ({
      id: row.id,
      name: row.name,
      amountCents: row.amountCents,
      points: row.points,
      bonusPoints: row.bonusPoints,
      totalPoints: (BigInt(row.points) + BigInt(row.bonusPoints)).toString(),
      sortOrder: Number(row.sortOrder),
      expiryDays: rules.expiryDays,
    }));
  }

  function mapOrderView(row: OrderRow): SsoOrderView {
    return {
      id: row.id,
      packageId: row.packageId,
      amountCents: String(row.amountCents),
      points: String(row.points),
      expiryDays:
        typeof row.expiryDays === "number" && Number.isInteger(row.expiryDays) && row.expiryDays >= 1 && row.expiryDays <= 3650
          ? row.expiryDays
          : null,
      payType: row.payType as PayType,
      provider: row.provider as PayProvider,
      state: row.state as SsoOrderView["state"],
      channelTradeNo: row.channelTradeNo,
      expiresAt: row.expiresAt.toISOString(),
      paidAt: row.paidAt ? row.paidAt.toISOString() : null,
      createdAt: row.createdAt.toISOString(),
    };
  }

  // 套餐按配置取价；快捷金额与自定义金额都按元计价，到账积分 = 金额 × 每元兑换积分。
  async function resolveOrderGoods(tx: SsoDatabase["sql"], input: CreateOrderInput) {
    if (input.packageId) {
      const packageId = packageIdSchema.parse(input.packageId);
      const rows = await tx`
        SELECT "name", "amountCents"::text AS "amountCents", "points"::text AS "points",
               "bonusPoints"::text AS "bonusPoints", "enabled"
        FROM "rechargePackages"
        WHERE "id" = ${packageId}::uuid
      ` as { name: string; amountCents: string; points: string; bonusPoints: string; enabled: boolean }[];
      const pkg = rows[0];
      if (!pkg || !pkg.enabled) throw Object.assign(new Error("充值套餐不存在或已下架"), { status: 404 });
      const basePoints = BigInt(pkg.points);
      const bonusPoints = BigInt(pkg.bonusPoints);
      return { packageId, name: pkg.name, amountCents: BigInt(pkg.amountCents), totalPoints: basePoints + bonusPoints, valid: basePoints > 0n && bonusPoints >= 0n };
    }
    const amountYuan = input.amountYuan;
    if (typeof amountYuan !== "number" || !Number.isSafeInteger(amountYuan) || amountYuan < 1) {
      throw Object.assign(new Error("请选择套餐或输入充值金额"), { status: 400 });
    }
    const [options, rules] = await Promise.all([readRechargeOptions(tx), readPointsRules(tx)]);
    const isPreset = options.presetYuan.includes(amountYuan);
    if (!isPreset) {
      if (!options.customEnabled) throw Object.assign(new Error("暂不支持自定义充值金额"), { status: 400 });
      if (amountYuan < options.customMinYuan || amountYuan > options.customMaxYuan) {
        throw Object.assign(new Error(`充值金额需在 ${options.customMinYuan}–${options.customMaxYuan} 元之间`), { status: 400 });
      }
    }
    const amount = BigInt(amountYuan);
    return { packageId: null, name: `${amountYuan} 元`, amountCents: amount * 100n, totalPoints: amount * rules.pointsPerYuan, valid: true };
  }

  async function startCheckout(
    provider: PayProvider,
    snapshot: ProviderSnapshots[PayProvider],
    input: { orderId: string; payType: PayType; subject: string; amountCents: bigint; channelExpiresAt: Date },
  ): Promise<CheckoutResult> {
    const checkout = {
      ...input,
      notifyUrl: notifyUrls[provider],
      returnUrl: `${originUrl.origin}/sso/wallet?order=${input.orderId}`,
    };
    switch (provider) {
      case "ezpay": return { url: buildEzpayCheckout(snapshot as ProviderSnapshots["ezpay"], checkout), providerRef: null };
      case "alipay": return buildAlipayCheckout(snapshot as ProviderSnapshots["alipay"], checkout);
      case "wechatPay": return createWechatNativeOrder(snapshot as ProviderSnapshots["wechatPay"], checkout, customFetch);
      case "stripe": return createStripeCheckout(snapshot as ProviderSnapshots["stripe"], checkout, customFetch);
    }
  }

  // 收款方标识：EZpay pid、支付宝 app_id、微信支付 mchid；Stripe 在下单后改为 Checkout Session ID。
  function merchantIdOf(provider: PayProvider, snapshot: ProviderSnapshots[PayProvider]): string {
    switch (provider) {
      case "ezpay": return (snapshot as ProviderSnapshots["ezpay"]).pid;
      case "alipay": return (snapshot as ProviderSnapshots["alipay"]).appId;
      case "wechatPay": return (snapshot as ProviderSnapshots["wechatPay"]).mchId;
      case "stripe": return "";
    }
  }

  async function createOrder(session: SsoAuthenticatedSession, input: CreateOrderInput): Promise<SsoCheckout> {
    if (session.tenant !== "coda") {
      throw Object.assign(new Error("仅 Coda Bot 账号支持积分充值"), { status: 403 });
    }
    const payType = payTypeSchema.parse(input.payType);
    const requestId = requestIdSchema.parse(input.requestId);
    // 官方渠道下单需要外部请求：先在短事务内锁定并登记订单，事务外下单，再回写收银台地址。
    const prepared = await database.sql.begin(async tx => {
      const userRows = await tx`
        SELECT "id", "tenant", "status" FROM "users" WHERE "id" = ${session.userId}::uuid FOR UPDATE
      ` as { id: string; tenant: string; status: string }[];
      if (!userRows[0] || userRows[0].tenant !== "coda" || userRows[0].status !== "active") {
        throw Object.assign(new Error("账号状态异常，无法发起充值"), { status: 403 });
      }
      const live = await tx`SELECT "id" FROM "sessions" WHERE "id" = ${session.id} AND "userId" = ${session.userId}::uuid AND "tenant" = 'coda' AND "revoked" = false FOR UPDATE`;
      if (!live.length || session.expiresAt <= Date.now()) throw Object.assign(new Error("登录会话已失效"), { status: 401 });

      const existingRows = await tx.unsafe(
        `SELECT ${orderColumns}, "checkoutUrl" FROM "orders" WHERE "userId" = $1::uuid AND "requestId" = $2 FOR UPDATE`,
        [session.userId, requestId],
      ) as (OrderRow & { checkoutUrl: string | null })[];
      const existing = existingRows[0];
      if (existing) {
        const requestedPackage = input.packageId ? packageIdSchema.parse(input.packageId) : null;
        const sameGoods = requestedPackage
          ? existing.packageId?.toLowerCase() === requestedPackage
          : existing.packageId === null && BigInt(existing.amountCents) === BigInt(input.amountYuan ?? 0) * 100n;
        if (!sameGoods || existing.payType !== payType) {
          throw Object.assign(new Error("幂等请求参数冲突"), { status: 409 });
        }
        if (existing.checkoutUrl) return { kind: "existing" as const, existing, checkoutUrl: existing.checkoutUrl };
        // 进程退出或回写失败会留下没有收银台地址的订单：创建期限内让请求稍后重试，超过期限即作废并释放请求键，本次重新建单。
        const createdAtMs = existing.createdAt.getTime();
        if (existing.state === "pending" && createdAtMs + creationDeadlineMs > Date.now()) {
          const retryAfterSeconds = Math.max(1, Math.ceil((createdAtMs + creationDeadlineMs - Date.now()) / 1000));
          throw Object.assign(new Error("订单正在创建，请稍后重试"), { status: 409, retryAfterSeconds });
        }
        await tx`
          UPDATE "orders"
          SET "state" = CASE WHEN "state" = 'pending' THEN 'expired' ELSE "state" END, "requestId" = NULL, "updatedAt" = now()
          WHERE "id" = ${existing.id} AND "checkoutUrl" IS NULL
        `;
      }

      const pendingRows = await tx`
        SELECT COUNT(*)::int AS "count", MIN("expiresAt") AS "earliestExpiresAt"
        FROM "orders"
        WHERE "userId" = ${session.userId}::uuid AND "state" = 'pending' AND "expiresAt" > now()
      ` as { count: number; earliestExpiresAt: Date | null }[];
      if ((pendingRows[0]?.count ?? 0) >= maxPendingOrdersPerUser) {
        const earliestMs = pendingRows[0]?.earliestExpiresAt ? pendingRows[0].earliestExpiresAt.getTime() : Date.now() + 60_000;
        const retryAfterSeconds = Math.max(1, Math.min(Math.ceil(stripeSessionLifetimeMs / 1000), Math.ceil((earliestMs - Date.now()) / 1000)));
        throw Object.assign(new Error("待支付订单过多，请先完成支付或等待订单过期"), { status: 429, code: "too_many_pending_orders", retryAfterSeconds });
      }

      const goods = await resolveOrderGoods(tx, input);
      const provider = await resolveProviderFor(tx, payType);
      if (!provider) throw Object.assign(new Error("该支付方式暂未开放，请选择其他方式"), { status: 503 });
      const snapshot = await resolveActiveProvider(database, tx, provider);
      const totalPoints = goods.totalPoints;
      if (!goods.valid || goods.amountCents <= 0n || goods.amountCents > maxSupportedAmountCents || totalPoints <= 0n || totalPoints * quotaPerPoint > maxPostgresBigInt) {
        throw Object.assign(new Error("充值金额或积分配置无效"), { status: 400 });
      }
      const { expiryDays } = await readPointsRules(tx);
      const orderId = randomUUID().replace(/-/g, "").toLowerCase();
      const expiresAt = new Date(Date.now() + (provider === "stripe" ? stripeSessionLifetimeMs : orderExpiryMs));
      const sealedMerchant = database.seal(snapshot, orderMerchantAad(orderId, userRows[0].id.toLowerCase()));
      const merchantId = merchantIdOf(provider, snapshot);
      const gatewayOrigin = provider === "ezpay" ? (snapshot as ProviderSnapshots["ezpay"]).gatewayOrigin : null;
      await tx`
        INSERT INTO "orders" (
          "id", "userId", "packageId", "requestId", "amountCents", "points", "expiryDays",
          "payType", "provider", "state", "gatewayOrigin", "pid", "sealedMerchant", "expiresAt"
        ) VALUES (
          ${orderId}, ${session.userId}::uuid, ${goods.packageId}::uuid, ${requestId},
          ${goods.amountCents.toString()}::bigint, ${totalPoints.toString()}::bigint, ${expiryDays},
          ${payType}, ${provider}, 'pending', ${gatewayOrigin}, ${merchantId || null}, ${sealedMerchant}, ${expiresAt}
        )
      `;
      return {
        kind: "created" as const,
        orderId,
        provider,
        snapshot,
        expiresAt,
        subject: `Coda Bot 积分充值 - ${goods.name}`.slice(0, 64),
        amountCents: goods.amountCents,
      };
    });

    if (prepared.kind === "existing") {
      return {
        order: mapOrderView(prepared.existing),
        checkoutUrl: prepared.checkoutUrl,
        checkoutKind: checkoutKindOf(prepared.existing.provider as PayProvider),
      };
    }

    let checkout: CheckoutResult;
    try {
      checkout = await startCheckout(prepared.provider, prepared.snapshot, {
        orderId: prepared.orderId,
        payType,
        subject: prepared.subject,
        amountCents: prepared.amountCents,
        channelExpiresAt: prepared.expiresAt,
      });
    } catch (error) {
      // 渠道没有受理时订单作废并解除幂等键，同一 requestId 重试会新建订单；Stripe 会话以订单号为幂等键，不会多建。
      await database.sql`
        UPDATE "orders" SET "state" = 'expired', "requestId" = NULL, "updatedAt" = now()
        WHERE "id" = ${prepared.orderId} AND "state" = 'pending' AND "checkoutUrl" IS NULL
      `;
      throw error;
    }
    const rows = await database.sql.unsafe(
      `UPDATE "orders"
       SET "checkoutUrl" = $1, "pid" = COALESCE($2, "pid"), "updatedAt" = now()
       WHERE "id" = $3 AND "state" = 'pending' AND "checkoutUrl" IS NULL
       RETURNING ${orderColumns}`,
      [checkout.url, checkout.providerRef, prepared.orderId],
    ) as OrderRow[];
    // 超过创建期限的订单可能已被作废：不返回收银台地址，避免用户为已失效的订单付款。
    if (!rows[0]) throw Object.assign(new Error("订单创建超时，请重新发起充值"), { status: 409 });
    return { order: mapOrderView(rows[0]), checkoutUrl: checkout.url, checkoutKind: checkoutKindOf(prepared.provider) };
  }

  async function getOrderForUser(session: SsoAuthenticatedSession, orderId: string): Promise<SsoOrderView> {
    const parsedId = orderIdSchema.safeParse(orderId.trim().toLowerCase());
    if (session.tenant !== "coda" || !parsedId.success) throw Object.assign(new Error("订单不存在"), { status: 404 });
    const rows = await database.sql.unsafe(
      `SELECT ${orderColumns} FROM "orders" WHERE "id" = $1 AND "userId" = $2::uuid`,
      [parsedId.data, session.userId],
    ) as OrderRow[];
    if (!rows[0]) throw Object.assign(new Error("订单不存在"), { status: 404 });
    return mapOrderView(rows[0]);
  }

  async function listOrdersForUser(session: SsoAuthenticatedSession, limit = 20): Promise<SsoOrderView[]> {
    if (session.tenant !== "coda") {
      throw Object.assign(new Error("仅 Coda Bot 账号支持查看充值订单"), { status: 403 });
    }
    const safeLimit = Math.min(Math.max(Math.trunc(limit) || 20, 1), 100);
    const rows = await database.sql.unsafe(
      `SELECT ${orderColumns} FROM "orders" WHERE "userId" = $1::uuid AND "checkoutUrl" IS NOT NULL
       ORDER BY "createdAt" DESC, "id" DESC LIMIT $2`,
      [session.userId, safeLimit],
    ) as OrderRow[];
    return rows.map(mapOrderView);
  }

  async function recordNotificationAudit(
    sqlOrTx: SsoDatabase["sql"],
    entry: {
      orderId: string;
      channelTradeNo: string | null;
      verified: boolean;
      outcome: string;
      summary: Record<string, unknown>;
      ip: string;
    },
  ) {
    await sqlOrTx`
      INSERT INTO "payNotifications" ("id", "orderId", "channelTradeNo", "verified", "outcome", "summary", "ip")
      VALUES (
        ${randomUUID()}::uuid,
        ${entry.orderId.slice(0, 64)},
        ${entry.channelTradeNo ? entry.channelTradeNo.slice(0, 128) : null},
        ${entry.verified},
        ${entry.outcome},
        ${entry.summary}::jsonb,
        ${entry.ip.slice(0, 128)}
      )
    `;
  }

  async function auditRejectedNotification(entry: {
    ip: string;
    method: string;
    reason: string;
    orderId?: unknown;
  }) {
    const candidateOrderId =
      typeof entry.orderId === "string" ? entry.orderId.trim().toLowerCase() : "";
    const parsedOrderId = orderIdSchema.safeParse(candidateOrderId);
    const safeMethod = /^[A-Z]{1,16}$/.test(entry.method) ? entry.method : "UNKNOWN";
    const safeReason = /^[a-z0-9_:-]{1,64}$/.test(entry.reason) ? entry.reason : "rejected_request";
    await recordNotificationAudit(database.sql, {
      orderId: parsedOrderId.success ? parsedOrderId.data : "unknown",
      channelTradeNo: null,
      verified: false,
      outcome: `rejected_${safeReason}`,
      summary: {
        source: "notify",
        method: safeMethod,
        reason: safeReason,
      },
      ip: entry.ip || "unknown",
    });
  }

  async function settleOrderInTransaction(
    tx: SsoDatabase["sql"],
    params: {
      orderId: string;
      channelTradeNo: string | null;
      notifiedAmountCents: bigint | null;
      notifiedPid: string;
      notifiedPayType?: string;
      tradeSuccess: boolean;
      source: "notify" | "reconcile";
      summary: Record<string, unknown>;
      ip: string;
    },
  ): Promise<{ accepted: boolean; outcome: string }> {
    const ownerRows = await tx`
      SELECT "id", "userId"
      FROM "orders"
      WHERE "id" = ${params.orderId}
    ` as { id: string; userId: string }[];
    const owner = ownerRows[0];
    if (!owner) {
      if (params.source === "notify") {
        await recordNotificationAudit(tx, {
          orderId: params.orderId,
          channelTradeNo: params.channelTradeNo,
          verified: false,
          outcome: "order_not_found",
          summary: params.summary,
          ip: params.ip,
        });
      }
      return { accepted: false, outcome: "order_not_found" };
    }

    const userRows = await tx`
      SELECT "id", "tenant", "status"
      FROM "users"
      WHERE "id" = ${owner.userId}::uuid
      FOR UPDATE
    ` as { id: string; tenant: string; status: string }[];

    const orderRows = await tx`
      SELECT "id", "userId", "amountCents"::text AS "amountCents", "points"::text AS "points",
             "payType", "provider", "state", "channelTradeNo", "pid", "expiresAt"
      FROM "orders"
      WHERE "id" = ${params.orderId}
      FOR UPDATE
    ` as {
      id: string;
      userId: string;
      amountCents: string;
      points: string;
      payType: string;
      provider: PayProvider;
      state: "pending" | "paid" | "expired" | "disputed";
      channelTradeNo: string | null;
      pid: string | null;
      expiresAt: Date;
    }[];

    const order = orderRows[0];
    if (!order || order.userId.toLowerCase() !== owner.userId.toLowerCase()) {
      if (params.source === "notify") {
        await recordNotificationAudit(tx, {
          orderId: params.orderId,
          channelTradeNo: params.channelTradeNo,
          verified: false,
          outcome: "order_not_found",
          summary: params.summary,
          ip: params.ip,
        });
      }
      return { accepted: false, outcome: "order_not_found" };
    }

    const expectedAmountCents = BigInt(order.amountCents);
    const expectedPoints = BigInt(order.points);
    const pidMatches = order.pid !== null && order.pid === params.notifiedPid;
    const payTypeMatches = params.notifiedPayType === order.payType;
    const amountMatches = params.notifiedAmountCents !== null && expectedAmountCents === params.notifiedAmountCents;
    const tradeNoValid = params.channelTradeNo !== null && tradeNoSchema.safeParse(params.channelTradeNo).success;

    if (order.state === "paid") {
      const idempotentMatch =
        params.tradeSuccess &&
        pidMatches &&
        payTypeMatches &&
        amountMatches &&
        tradeNoValid &&
        order.channelTradeNo === params.channelTradeNo;
      const outcome = idempotentMatch ? "idempotent_paid" : "paid_mismatch_rejected";
      if (params.source === "notify") {
        await recordNotificationAudit(tx, {
          orderId: order.id,
          channelTradeNo: params.channelTradeNo,
          verified: true,
          outcome,
          summary: { ...params.summary, source: params.source },
          ip: params.ip,
        });
      }
      return { accepted: idempotentMatch, outcome };
    }

    if (order.state === "expired" || order.state === "disputed") {
      const outcome =
        order.state === "expired" && params.tradeSuccess
          ? "already_expired_paid_received"
          : `already_${order.state}`;
      await recordNotificationAudit(tx, {
        orderId: order.id,
        channelTradeNo: params.channelTradeNo,
        verified: true,
        outcome,
        summary: { ...params.summary, source: params.source },
        ip: params.ip,
      });
      return { accepted: false, outcome };
    }

    if (!amountMatches || !pidMatches || !payTypeMatches || !tradeNoValid) {
      const outcome = !amountMatches
        ? "disputed_amount_mismatch"
        : !pidMatches
          ? "disputed_pid_mismatch"
          : !payTypeMatches
            ? "disputed_paytype_mismatch"
            : "disputed_invalid_trade_no";
      await tx`
        UPDATE "orders"
        SET "state" = 'disputed', "updatedAt" = now()
        WHERE "id" = ${order.id} AND "state" = 'pending'
      `;
      await recordNotificationAudit(tx, {
        orderId: order.id,
        channelTradeNo: params.channelTradeNo,
        verified: true,
        outcome,
        summary: { ...params.summary, source: params.source },
        ip: params.ip,
      });
      return { accepted: false, outcome };
    }

    if (!params.tradeSuccess) {
      const outcome = "pending_status_not_success";
      await recordNotificationAudit(tx, {
        orderId: order.id,
        channelTradeNo: params.channelTradeNo,
        verified: true,
        outcome,
        summary: { ...params.summary, source: params.source },
        ip: params.ip,
      });
      return { accepted: false, outcome };
    }

    const validChannelTradeNo = params.channelTradeNo!;

    // 官方渠道按渠道侧关单时间拒收过期付款，成功通知即代表在有效期内付款；EZpay 没有渠道侧关单，过期后到账按异常处理。
    if (order.provider === "ezpay" && order.expiresAt.getTime() <= Date.now()) {
      await tx`
        UPDATE "orders"
        SET "state" = 'disputed', "updatedAt" = now()
        WHERE "id" = ${order.id} AND "state" = 'pending'
      `;
      await recordNotificationAudit(tx, {
        orderId: order.id,
        channelTradeNo: validChannelTradeNo,
        verified: true,
        outcome: "disputed_paid_after_expiry",
        summary: { ...params.summary, source: params.source },
        ip: params.ip,
      });
      return { accepted: false, outcome: "disputed_paid_after_expiry" };
    }

    await tx`SELECT pg_advisory_xact_lock(hashtext(${`payTrade:${validChannelTradeNo}`}))`;
    const dupRows = await tx`
      SELECT "id" FROM "orders"
      WHERE "channelTradeNo" = ${validChannelTradeNo} AND "id" <> ${order.id}
      LIMIT 1
    ` as { id: string }[];
    if (dupRows[0]) {
      await tx`
        UPDATE "orders"
        SET "state" = 'disputed', "updatedAt" = now()
        WHERE "id" = ${order.id} AND "state" = 'pending'
      `;
      await recordNotificationAudit(tx, {
        orderId: order.id,
        channelTradeNo: validChannelTradeNo,
        verified: true,
        outcome: "disputed_duplicate_trade_no",
        summary: { ...params.summary, source: params.source },
        ip: params.ip,
      });
      return { accepted: false, outcome: "disputed_duplicate_trade_no" };
    }

    if (!userRows[0] || userRows[0].tenant !== "coda") {
      await tx`
        UPDATE "orders"
        SET "state" = 'disputed', "updatedAt" = now()
        WHERE "id" = ${order.id} AND "state" = 'pending'
      `;
      await recordNotificationAudit(tx, {
        orderId: order.id,
        channelTradeNo: validChannelTradeNo,
        verified: true,
        outcome: "disputed_invalid_user_tenant",
        summary: { ...params.summary, source: params.source },
        ip: params.ip,
      });
      return { accepted: false, outcome: "disputed_invalid_user_tenant" };
    }

    await tx`
      INSERT INTO "wallets" ("userId", "balance", "updatedAt")
      VALUES (${order.userId}::uuid, 0, now())
      ON CONFLICT ("userId") DO NOTHING
    `;
    await tx`SELECT "ssoExpireUserAvailablePoints"(${order.userId}::uuid)`;
    const walletRows = await tx`
      SELECT "balance"::text AS "balance"
      FROM "wallets"
      WHERE "userId" = ${order.userId}::uuid
      FOR UPDATE
    ` as { balance: string }[];
    const holdSumRows = await tx`
      SELECT COALESCE(SUM("heldPoints"), 0)::text AS "heldPoints"
      FROM "holds"
      WHERE "userId" = ${order.userId}::uuid AND "state" = 'held'
    ` as { heldPoints: string }[];
    const activeHeldPoints = BigInt(holdSumRows[0]?.heldPoints ?? "0");
    const currentBalance = BigInt(walletRows[0]?.balance ?? "0");
    // 订单分值为积分，账本列存 quota。
    const expectedQuota = expectedPoints * quotaPerPoint;
    const balanceAfter = currentBalance + expectedQuota;

    if (
      expectedPoints <= 0n ||
      expectedQuota > maxPostgresBigInt ||
      balanceAfter > maxPostgresBigInt ||
      balanceAfter + activeHeldPoints > maxPostgresBigInt
    ) {
      await tx`
        UPDATE "orders"
        SET "state" = 'disputed', "updatedAt" = now()
        WHERE "id" = ${order.id} AND "state" = 'pending'
      `;
      await recordNotificationAudit(tx, {
        orderId: order.id,
        channelTradeNo: validChannelTradeNo,
        verified: true,
        outcome: "disputed_balance_overflow",
        summary: { ...params.summary, source: params.source },
        ip: params.ip,
      });
      return { accepted: false, outcome: "disputed_balance_overflow" };
    }

    await tx`
      UPDATE "orders"
      SET "state" = 'paid',
          "channelTradeNo" = ${validChannelTradeNo},
          "paidAt" = now(),
          "updatedAt" = now()
      WHERE "id" = ${order.id} AND "state" = 'pending'
    `;
    await tx`
      UPDATE "wallets"
      SET "balance" = ${balanceAfter.toString()}::bigint,
          "updatedAt" = now()
      WHERE "userId" = ${order.userId}::uuid
    `;
    await tx`
      INSERT INTO "ledger" (
        "id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note"
      ) VALUES (
        ${randomUUID()}::uuid,
        ${order.userId}::uuid,
        'recharge',
        ${expectedQuota.toString()}::bigint,
        ${balanceAfter.toString()}::bigint,
        'order',
        ${order.id},
        ${`${providerLabels[order.provider] ?? order.provider} 充值入账 (${order.payType})`}
      )
    `;
    await recordNotificationAudit(tx, {
      orderId: order.id,
      channelTradeNo: validChannelTradeNo,
      verified: true,
      outcome: params.source === "reconcile" ? "reconciled_paid" : "paid",
      summary: { ...params.summary, source: params.source },
      ip: params.ip,
    });
    return { accepted: true, outcome: params.source === "reconcile" ? "reconciled_paid" : "paid" };
  }


  function resolveOrderSnapshot<P extends PayProvider>(provider: P, orderRow: { id: string; userId: string; sealedMerchant: string | null }): ProviderSnapshots[P] | null {
    if (!orderRow.sealedMerchant) return null;
    try {
      return database.unseal<ProviderSnapshots[P]>(orderRow.sealedMerchant, orderMerchantAad(orderRow.id, orderRow.userId.toLowerCase()));
    } catch {
      return null;
    }
  }

  async function readOrderMeta(orderId: string) {
    const rows = await database.sql`
      SELECT "id", "userId", "provider", "sealedMerchant" FROM "orders" WHERE "id" = ${orderId}
    ` as { id: string; userId: string; provider: PayProvider; sealedMerchant: string | null }[];
    return rows[0] ?? null;
  }

  async function settleReport(report: TradeReport, source: "notify" | "reconcile", ip: string) {
    const parsedTradeNo = tradeNoSchema.safeParse(report.tradeNo ?? "");
    return database.sql.begin(async tx => settleOrderInTransaction(tx, {
      orderId: report.orderId,
      channelTradeNo: parsedTradeNo.success ? parsedTradeNo.data : null,
      notifiedAmountCents: report.amountCents,
      notifiedPid: report.merchantId,
      notifiedPayType: report.payType,
      tradeSuccess: report.success,
      source,
      summary: report.summary,
      ip,
    }));
  }

  async function rejectNotification(orderId: string, tradeNo: string | null, outcome: string, summary: Record<string, unknown>, ip: string, verified = false) {
    await recordNotificationAudit(database.sql, { orderId: orderId || "unknown", channelTradeNo: tradeNo, verified, outcome, summary, ip });
  }

  // EZpay 与支付宝的通知参数里带商户订单号：先按订单取下单时的凭据快照，再验签。
  async function notifyBySnapshot(
    provider: "ezpay" | "alipay",
    rawParams: Record<string, string>,
    ip: string,
  ): Promise<{ body: "success" | "fail"; outcome: string }> {
    const summary = provider === "ezpay" ? ezpaySummary(rawParams) : alipayNotifySummary(rawParams);
    const rawOrderId = (rawParams.out_trade_no ?? "").trim().toLowerCase();
    const rawTradeNo = tradeNoSchema.safeParse((rawParams.trade_no ?? "").trim());
    const tradeNo = rawTradeNo.success ? rawTradeNo.data : null;
    if (!orderIdSchema.safeParse(rawOrderId).success) {
      await rejectNotification(rawOrderId, tradeNo, "invalid_order_id", summary, ip);
      return { body: "fail", outcome: "invalid_order_id" };
    }
    const meta = await readOrderMeta(rawOrderId);
    if (!meta || meta.provider !== provider) {
      await rejectNotification(rawOrderId, tradeNo, "order_not_found", summary, ip);
      return { body: "fail", outcome: "order_not_found" };
    }
    let report: TradeReport | null = null;
    if (provider === "ezpay") {
      const snapshot = resolveOrderSnapshot("ezpay", meta);
      report = snapshot && verifyEzpayMd5Sign(rawParams, snapshot.merchantKey) ? ezpayReport(rawParams) : null;
    } else {
      const snapshot = resolveOrderSnapshot("alipay", meta);
      report = snapshot ? verifyAlipayNotify(rawParams, snapshot) : null;
    }
    if (!report) {
      await rejectNotification(rawOrderId, tradeNo, "invalid_signature", summary, ip);
      return { body: "fail", outcome: "invalid_signature" };
    }
    const result = await settleReport(report, "notify", ip);
    // EZpay 沿用原行为：未入账回 fail；支付宝验签通过后结果均已记录，回 success 让支付宝停止重发。
    const acknowledged = provider === "alipay" || result.accepted;
    return { body: acknowledged ? "success" : "fail", outcome: result.outcome };
  }

  function notify(rawParams: Record<string, string>, ip: string) {
    return notifyBySnapshot("ezpay", rawParams, ip);
  }

  function notifyAlipay(rawParams: Record<string, string>, ip: string) {
    return notifyBySnapshot("alipay", rawParams, ip);
  }

  // 微信支付回调资源加密，只能用当前配置的商户证书验签与解密；结算时再核对订单记录的商户号。
  // ACT: 管理员更换微信支付密钥后，换钥前未付的订单回调会验签失败，由定时对账用订单快照补单。
  async function notifyWechat(headers: Headers, rawBody: string, ip: string): Promise<{ accepted: boolean; outcome: string }> {
    const stored = await readStoredProviderConfig(database.sql, "wechatPay");
    const snapshot = stored?.sealedMerchant ? unsealProviderSnapshot(database, "wechatPay", stored) : null;
    const event = snapshot ? readWechatNotify(headers, rawBody, snapshot) : null;
    if (!event) {
      await rejectNotification("unknown", null, "invalid_signature", { provider: "wechatPay" }, ip);
      return { accepted: false, outcome: "invalid_signature" };
    }
    if (!event.report) return { accepted: true, outcome: "ignored_event" };
    return verifiedReport("wechatPay", event.report, ip);
  }

  // Stripe 事件明文里带订单号：按订单取下单时的 Webhook 密钥验签，取不到时用当前配置。
  async function notifyStripe(signatureHeader: string, rawBody: string, ip: string): Promise<{ accepted: boolean; outcome: string }> {
    let candidateOrderId = "";
    try {
      const parsed = JSON.parse(rawBody) as { data?: { object?: { client_reference_id?: unknown } } };
      const ref = parsed.data?.object?.client_reference_id;
      candidateOrderId = typeof ref === "string" ? ref.trim().toLowerCase() : "";
    } catch {
      await rejectNotification("unknown", null, "invalid_body", { provider: "stripe" }, ip);
      return { accepted: false, outcome: "invalid_body" };
    }
    const meta = orderIdSchema.safeParse(candidateOrderId).success ? await readOrderMeta(candidateOrderId) : null;
    const fromOrder = meta?.provider === "stripe" ? resolveOrderSnapshot("stripe", meta) : null;
    const stored = fromOrder ? null : await readStoredProviderConfig(database.sql, "stripe");
    const snapshot = fromOrder ?? (stored?.sealedMerchant ? unsealProviderSnapshot(database, "stripe", stored) : null);
    const event = snapshot ? readStripeEvent(signatureHeader, rawBody, snapshot) : null;
    if (!event) {
      await rejectNotification(candidateOrderId, null, "invalid_signature", { provider: "stripe" }, ip);
      return { accepted: false, outcome: "invalid_signature" };
    }
    if (!event.report) return { accepted: true, outcome: "ignored_event" };
    return verifiedReport("stripe", event.report, ip);
  }

  async function verifiedReport(provider: PayProvider, report: TradeReport, ip: string): Promise<{ accepted: boolean; outcome: string }> {
    // 验签已通过：无论结果如何都已写审计并确认收到，避免渠道反复重发已判定的通知。
    if (!orderIdSchema.safeParse(report.orderId).success) {
      await rejectNotification(report.orderId, null, "invalid_order_id", report.summary, ip, true);
      return { accepted: true, outcome: "invalid_order_id" };
    }
    const meta = await readOrderMeta(report.orderId);
    if (!meta || meta.provider !== provider) {
      await rejectNotification(report.orderId, null, "order_not_found", report.summary, ip, true);
      return { accepted: true, outcome: "order_not_found" };
    }
    const result = await settleReport(report, "notify", ip);
    return { accepted: true, outcome: result.outcome };
  }

  async function recordReconcileFailure(
    orderId: string,
    expiresAt: Date,
    category: string,
    detail: Record<string, string>,
    graceMs = 0,
  ): Promise<boolean> {
    return database.sql.begin(async tx => {
      const ownerRows = await tx`
        SELECT "userId" FROM "orders" WHERE "id" = ${orderId}
      ` as { userId: string }[];
      if (!ownerRows[0]) return false;
      await tx`SELECT "id" FROM "users" WHERE "id" = ${ownerRows[0].userId}::uuid FOR UPDATE`;
      const locked = await tx`
        SELECT "state", "expiresAt" FROM "orders" WHERE "id" = ${orderId} FOR UPDATE
      ` as { state: string; expiresAt: Date }[];
      if (locked[0]?.state !== "pending") return false;

      const deadline = Math.min(locked[0].expiresAt.getTime(), expiresAt.getTime()) + graceMs;
      const isPastExpiry = deadline <= Date.now();
      const outcome = isPastExpiry ? `disputed_reconcile_${category}` : `reconcile_retry_${category}`;
      const nextRetryAt = isPastExpiry ? null : new Date(Date.now() + reconcileIntervalMs).toISOString();
      if (isPastExpiry) {
        await tx`
          UPDATE "orders"
          SET "state" = 'disputed', "updatedAt" = now()
          WHERE "id" = ${orderId} AND "state" = 'pending'
        `;
      }
      await recordNotificationAudit(tx, {
        orderId,
        channelTradeNo: null,
        verified: false,
        outcome,
        summary: {
          source: "reconcile",
          category,
          nextRetryAt,
          ...detail,
        },
        ip: "reconcile",
      });
      return isPastExpiry;
    });
  }


  async function queryOrder(provider: PayProvider, snapshot: ProviderSnapshots[PayProvider], order: { id: string; pid: string | null }): Promise<QueryResult> {
    switch (provider) {
      case "ezpay": return queryEzpayOrder(snapshot as ProviderSnapshots["ezpay"], order.id, customFetch);
      case "alipay": return queryAlipayOrder(snapshot as ProviderSnapshots["alipay"], order.id, customFetch);
      case "wechatPay": return queryWechatOrder(snapshot as ProviderSnapshots["wechatPay"], order.id, customFetch);
      case "stripe":
        if (!order.pid) return { kind: "unpaid", reportedOrderId: "" };
        return queryStripeSession(snapshot as ProviderSnapshots["stripe"], order.pid, customFetch);
    }
  }

  async function markDisputedOrderIdMismatch(orderId: string, report: TradeReport) {
    let disputed = false;
    await database.sql.begin(async tx => {
      const ownerRows = await tx`SELECT "userId" FROM "orders" WHERE "id" = ${orderId}` as { userId: string }[];
      if (!ownerRows[0]) return;
      await tx`SELECT "id" FROM "users" WHERE "id" = ${ownerRows[0].userId}::uuid FOR UPDATE`;
      const updated = await tx`
        UPDATE "orders" SET "state" = 'disputed', "updatedAt" = now()
        WHERE "id" = ${orderId} AND "state" = 'pending'
        RETURNING "id"
      ` as { id: string }[];
      if (!updated[0]) return;
      const tradeNo = tradeNoSchema.safeParse(report.tradeNo ?? "");
      await recordNotificationAudit(tx, {
        orderId,
        channelTradeNo: tradeNo.success ? tradeNo.data : null,
        verified: true,
        outcome: "disputed_order_id_mismatch",
        summary: { ...report.summary, source: "reconcile" },
        ip: "reconcile",
      });
      disputed = true;
    });
    return disputed;
  }

  async function reconcilePendingOrders(): Promise<{ checked: number; settled: number; expired: number; disputed: number }> {
    if (activeReconcilePromise) {
      return activeReconcilePromise as Promise<{ checked: number; settled: number; expired: number; disputed: number }>;
    }

    const run = async () => {
      const pendingRows = await database.sql`
        SELECT "id", "userId", "provider", "pid", "sealedMerchant", "expiresAt", "checkoutUrl", "createdAt"
        FROM "orders"
        WHERE "state" = 'pending'
          AND "createdAt" <= now() - (${reconcileMinAgeSeconds} * interval '1 second')
        ORDER BY "updatedAt" ASC, "id" ASC
        LIMIT ${reconcileBatchSize}
      ` as { id: string; userId: string; provider: PayProvider; pid: string | null; sealedMerchant: string | null; expiresAt: Date; checkoutUrl: string | null; createdAt: Date }[];

      let checked = 0;
      let settled = 0;
      let expired = 0;
      let disputed = 0;

      for (const row of pendingRows) {
        if (stopped) break;
        checked += 1;
        const graceMs = graceMsOf(row.provider);
        await database.sql`UPDATE "orders" SET "updatedAt" = now() WHERE "id" = ${row.id} AND "state" = 'pending'`;
        // 创建中断的订单没有收银台地址，用户拿不到付款入口：超过创建期限即作废并释放请求键，不占待支付名额。
        if (!row.checkoutUrl) {
          if (row.createdAt.getTime() + creationDeadlineMs <= Date.now()) {
            const updated = await database.sql`
              UPDATE "orders" SET "state" = 'expired', "requestId" = NULL, "updatedAt" = now()
              WHERE "id" = ${row.id} AND "state" = 'pending' AND "checkoutUrl" IS NULL
                AND "createdAt" <= now() - (${creationDeadlineMs / 1000} * interval '1 second')
              RETURNING "id"
            ` as { id: string }[];
            if (updated[0]) expired += 1;
          }
          continue;
        }
        const snapshot = resolveOrderSnapshot(row.provider, row);
        if (!snapshot) {
          if (await recordReconcileFailure(row.id, row.expiresAt, "missing_merchant_snapshot", { out_trade_no: row.id }, graceMs)) disputed += 1;
          continue;
        }

        let result: QueryResult;
        try {
          result = await queryOrder(row.provider, snapshot, row);
        } catch (error) {
          const category = typeof (error as { category?: unknown })?.category === "string" ? (error as { category: string }).category : "transport_or_parse_error";
          const detail = (error as { detail?: Record<string, string> })?.detail ?? {};
          if (await recordReconcileFailure(row.id, row.expiresAt, category, { out_trade_no: row.id, ...detail }, graceMs)) disputed += 1;
          continue;
        }

        if (result.kind === "paid") {
          if (result.report.orderId !== row.id) {
            if (await markDisputedOrderIdMismatch(row.id, result.report)) disputed += 1;
            continue;
          }
          const res = await settleReport(result.report, "reconcile", "reconcile");
          if (res.accepted) settled += 1;
          else if (res.outcome.startsWith("disputed")) disputed += 1;
        } else if (result.kind === "unpaid") {
          if (result.reportedOrderId && result.reportedOrderId !== row.id) {
            if (await recordReconcileFailure(row.id, row.expiresAt, "unpaid_order_id_mismatch", { out_trade_no: row.id }, graceMs)) disputed += 1;
            continue;
          }
          if (row.expiresAt.getTime() + graceMs <= Date.now()) {
            const updated = await database.sql`
              UPDATE "orders"
              SET "state" = 'expired', "updatedAt" = now()
              WHERE "id" = ${row.id} AND "state" = 'pending' AND "expiresAt" <= now() - (${graceMs / 1000} * interval '1 second')
              RETURNING "id"
            ` as { id: string }[];
            if (updated[0]) expired += 1;
          }
        } else if (await recordReconcileFailure(row.id, row.expiresAt, "gateway_query_rejected", { out_trade_no: row.id, ...result.detail }, graceMs)) {
          disputed += 1;
        }
      }

      return { checked, settled, expired, disputed };
    };

    const promise = run().finally(() => {
      if (activeReconcilePromise === promise) activeReconcilePromise = null;
    });
    activeReconcilePromise = promise;
    return promise;
  }

  async function stopReconcileLoop() {
    stopped = true;
    if (activeReconcilePromise) await activeReconcilePromise.catch(() => {});
  }

  return {
    notifyUrls,
    listPayMethods,
    readOptions,
    listPackages,
    createOrder,
    getOrderForUser,
    listOrdersForUser,
    notify,
    notifyAlipay,
    notifyWechat,
    notifyStripe,
    auditRejectedNotification,
    reconcilePendingOrders,
    stopReconcileLoop,
  };
}

export type SsoPayments = ReturnType<typeof createSsoPayments>;
