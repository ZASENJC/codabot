import { createHash, randomUUID, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import { quotaPerPoint } from "@coda/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import { assertHttpsOrLoopbackOrigin, createSafeOutboundFetch } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";

export type EzpayMerchantSnapshot = {
  gatewayOrigin: string;
  pid: string;
  merchantKey: string;
};

type StoredEzpayConfig = {
  enabled: boolean;
  gatewayOrigin: string;
  pid: string;
  keyLast4: string;
  sealedMerchant: string;
};

export type PublicEzpayConfig = {
  enabled: boolean;
  gatewayOrigin: string;
  pid: string;
  keyLast4: string;
};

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

export type SsoOrderView = {
  id: string;
  packageId: string | null;
  amountCents: string;
  points: string;
  expiryDays: number | null;
  payType: "alipay" | "wxpay";
  state: "pending" | "paid" | "expired" | "disputed";
  channelTradeNo: string | null;
  expiresAt: string;
  paidAt: string | null;
  createdAt: string;
};

const ezpayConfigAad = "ssoConfig:payEzpay:merchant";
const orderExpiryMs = 5 * 60 * 1000;
const reconcileIntervalMs = 60 * 1000;
const reconcileMinAgeSeconds = 30;
const reconcileBatchSize = 25;
const maxPendingOrdersPerUser = 5;
const maxSupportedAmountCents = 99999999999999n;
const maxPostgresBigInt = 9223372036854775807n;

const pidSchema = z.string().trim().regex(/^[0-9]{1,32}$/, "商户号 pid 格式无效");
const merchantKeySchema = z.string().min(8, "商户密钥长度不能少于 8 位").max(256, "商户密钥长度过长").refine(v => v === v.trim(), "商户密钥首尾不能包含空白字符");
const payTypeSchema = z.enum(["alipay", "wxpay"]);
const orderIdSchema = z.string().regex(/^[0-9a-f]{32}$/, "订单号格式无效");
const requestIdSchema = z.string().trim().uuid("requestId 必须是合法的 UUID").transform(v => v.toLowerCase());
const packageIdSchema = z.string().trim().uuid("套餐 ID 必须是合法的 UUID").transform(v => v.toLowerCase());
const tradeNoSchema = z.string().trim().min(1).max(128).regex(/^[A-Za-z0-9._:-]+$/);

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

export function formatAmountCentsToYuan(amountCents: bigint): string {
  if (amountCents <= 0n || amountCents > maxSupportedAmountCents) {
    throw Object.assign(new Error("订单金额超出支持范围"), { status: 400 });
  }
  const whole = amountCents / 100n;
  const frac = amountCents % 100n;
  return `${whole.toString()}.${frac.toString().padStart(2, "0")}`;
}

export function parseYuanToAmountCents(raw: string): bigint | null {
  const trimmed = raw.trim();
  const match = /^([0-9]{1,12})(?:\.([0-9]{1,2}))?$/.exec(trimmed);
  if (!match) return null;
  const whole = BigInt(match[1]);
  const fracText = (match[2] ?? "").padEnd(2, "0");
  const frac = BigInt(fracText);
  const cents = whole * 100n + frac;
  return cents > 0n && cents <= maxSupportedAmountCents ? cents : null;
}

export function computeEzpayMd5Sign(params: Record<string, string>, merchantKey: string): string {
  const pairs = Object.keys(params)
    .filter(key => key !== "sign" && key !== "sign_type" && params[key] !== undefined && params[key] !== "")
    .sort()
    .map(key => `${key}=${params[key]}`);
  const preSign = `${pairs.join("&")}${merchantKey}`;
  return createHash("md5").update(preSign, "utf8").digest("hex");
}

export function verifyEzpayMd5Sign(params: Record<string, string>, merchantKey: string): boolean {
  const provided = (params.sign ?? "").trim().toLowerCase();
  if (!/^[0-9a-f]{32}$/.test(provided)) return false;
  const expected = computeEzpayMd5Sign(params, merchantKey).toLowerCase();
  const a = Buffer.from(provided, "utf8");
  const b = Buffer.from(expected, "utf8");
  return a.length === b.length && timingSafeEqual(a, b);
}

function sanitizeNotificationSummary(params: Record<string, string>): Record<string, string> {
  const allowedKeys = ["pid", "trade_no", "out_trade_no", "type", "name", "money", "trade_status", "sign_type"];
  const summary: Record<string, string> = {};
  for (const key of allowedKeys) {
    const val = params[key];
    if (typeof val === "string" && val.length <= 256) {
      summary[key] = val;
    }
  }
  return summary;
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
  const notifyUrl = `${originUrl.origin}/api/sso/pay/ezpay/notify`;
  let activeReconcilePromise: Promise<unknown> | null = null;
  let stopped = false;

  function orderMerchantAad(orderId: string, userId: string): string {
    return `orderMerchant:${orderId}:${userId}`;
  }

  async function readStoredConfig(
    sqlOrTx: SsoDatabase["sql"] = database.sql,
    lockForUpdate = false,
  ): Promise<StoredEzpayConfig | null> {
    const rows = (lockForUpdate
      ? await sqlOrTx`
          SELECT "value" FROM "ssoConfig" WHERE "key" = 'payEzpay' FOR UPDATE
        `
      : await sqlOrTx`
          SELECT "value" FROM "ssoConfig" WHERE "key" = 'payEzpay'
        `) as { value: StoredEzpayConfig }[];
    return rows[0]?.value ?? null;
  }

  async function readConfig(): Promise<PublicEzpayConfig | null> {
    const stored = await readStoredConfig();
    if (!stored) return null;
    return {
      enabled: Boolean(stored.enabled),
      gatewayOrigin: stored.gatewayOrigin,
      pid: stored.pid,
      keyLast4: stored.keyLast4,
    };
  }

  async function resolveActiveMerchant(
    sqlOrTx: SsoDatabase["sql"] = database.sql,
  ): Promise<{ enabled: boolean; snapshot: EzpayMerchantSnapshot }> {
    const stored = await readStoredConfig(sqlOrTx);
    if (!stored || !stored.enabled) {
      throw Object.assign(new Error("在线充值暂未开放，请联系管理员"), { status: 503 });
    }
    const snapshot = database.unseal<EzpayMerchantSnapshot>(stored.sealedMerchant, ezpayConfigAad);
    const validatedOrigin = assertHttpsOrLoopbackOrigin(snapshot.gatewayOrigin, "EZpay 网关地址").origin;
    const validatedPid = pidSchema.parse(snapshot.pid);
    const validatedKey = merchantKeySchema.parse(snapshot.merchantKey);
    return {
      enabled: stored.enabled,
      snapshot: {
        gatewayOrigin: validatedOrigin,
        pid: validatedPid,
        merchantKey: validatedKey,
      },
    };
  }

  async function saveConfig({
    gatewayOrigin,
    pid,
    merchantKey,
    enabled = true,
  }: {
    gatewayOrigin: string;
    pid: string;
    merchantKey?: string;
    enabled?: boolean;
  }): Promise<PublicEzpayConfig> {
    const validatedOrigin = assertHttpsOrLoopbackOrigin(gatewayOrigin.trim(), "EZpay 网关地址").origin;
    const validatedPid = pidSchema.parse(pid);

    return database.sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(hashtext('ssoConfig:payEzpay'))`;
      const existing = await readStoredConfig(tx, true);

      let resolvedKey: string;
      if (merchantKey !== undefined && merchantKey !== "") {
        resolvedKey = merchantKeySchema.parse(merchantKey);
      } else if (existing?.sealedMerchant) {
        const prev = database.unseal<EzpayMerchantSnapshot>(existing.sealedMerchant, ezpayConfigAad);
        const prevOrigin = assertHttpsOrLoopbackOrigin(prev.gatewayOrigin, "EZpay 网关地址").origin;
        const prevPid = pidSchema.parse(prev.pid);
        if (prevOrigin !== validatedOrigin || prevPid !== validatedPid) {
          throw Object.assign(new Error("修改网关地址或商户号 pid 时必须重新提供商户密钥"), { status: 400 });
        }
        resolvedKey = merchantKeySchema.parse(prev.merchantKey);
      } else {
        throw Object.assign(new Error("首次配置 EZpay 商户必须提供商户密钥"), { status: 400 });
      }

      const snapshot: EzpayMerchantSnapshot = {
        gatewayOrigin: validatedOrigin,
        pid: validatedPid,
        merchantKey: resolvedKey,
      };
      const value: StoredEzpayConfig = {
        enabled: Boolean(enabled),
        gatewayOrigin: validatedOrigin,
        pid: validatedPid,
        keyLast4: resolvedKey.slice(-4),
        sealedMerchant: database.seal(snapshot, ezpayConfigAad),
      };

      await tx`
        INSERT INTO "ssoConfig" ("key", "value", "updatedAt")
        VALUES ('payEzpay', ${value}::jsonb, now())
        ON CONFLICT ("key") DO UPDATE SET
          "value" = EXCLUDED."value",
          "updatedAt" = now()
      `;

      return {
        enabled: value.enabled,
        gatewayOrigin: value.gatewayOrigin,
        pid: value.pid,
        keyLast4: value.keyLast4,
      };
    });
  }

  async function readCurrentExpiryDays(
    sqlOrTx: SsoDatabase["sql"] = database.sql,
  ): Promise<number | null> {
    const rows = await sqlOrTx`
      SELECT "value" FROM "ssoConfig" WHERE "key" = 'points'
    ` as { value: { expiryDays?: unknown } }[];
    const raw = rows[0]?.value?.expiryDays;
    if (typeof raw === "number" && Number.isInteger(raw) && raw >= 1 && raw <= 3650) {
      return raw;
    }
    if (typeof raw === "string" && /^[0-9]+$/.test(raw)) {
      const parsed = Number(raw);
      if (Number.isInteger(parsed) && parsed >= 1 && parsed <= 3650) {
        return parsed;
      }
    }
    return null;
  }

  async function listPackages(): Promise<RechargePackageView[]> {
    const [rows, expiryDays] = await Promise.all([
      database.sql`
        SELECT "id", "name", "amountCents"::text AS "amountCents", "points"::text AS "points",
               "bonusPoints"::text AS "bonusPoints", "sortOrder"
        FROM "rechargePackages"
        WHERE "enabled" = true
        ORDER BY "sortOrder" ASC, "amountCents" ASC, "id" ASC
      ` as Promise<{
        id: string;
        name: string;
        amountCents: string;
        points: string;
        bonusPoints: string;
        sortOrder: number;
      }[]>,
      readCurrentExpiryDays(database.sql),
    ]);
    return rows.map(row => {
      const basePoints = BigInt(row.points);
      const bonusPoints = BigInt(row.bonusPoints);
      return {
        id: row.id,
        name: row.name,
        amountCents: row.amountCents,
        points: row.points,
        bonusPoints: row.bonusPoints,
        totalPoints: (basePoints + bonusPoints).toString(),
        sortOrder: Number(row.sortOrder),
        expiryDays,
      };
    });
  }

  function mapOrderView(row: {
    id: string;
    packageId: string | null;
    amountCents: string;
    points: string;
    expiryDays?: number | null;
    payType: string;
    state: string;
    channelTradeNo: string | null;
    expiresAt: Date;
    paidAt: Date | null;
    createdAt: Date;
  }): SsoOrderView {
    return {
      id: row.id,
      packageId: row.packageId,
      amountCents: String(row.amountCents),
      points: String(row.points),
      expiryDays:
        typeof row.expiryDays === "number" &&
        Number.isInteger(row.expiryDays) &&
        row.expiryDays >= 1 &&
        row.expiryDays <= 3650
          ? row.expiryDays
          : null,
      payType: row.payType as "alipay" | "wxpay",
      state: row.state as SsoOrderView["state"],
      channelTradeNo: row.channelTradeNo,
      expiresAt: row.expiresAt.toISOString(),
      paidAt: row.paidAt ? row.paidAt.toISOString() : null,
      createdAt: row.createdAt.toISOString(),
    };
  }

  function buildCheckoutUrl(
    snapshot: EzpayMerchantSnapshot,
    order: { id: string; payType: "alipay" | "wxpay"; name: string; amountCents: bigint },
  ): string {
    const returnUrl = `${originUrl.origin}/sso/wallet?order=${order.id}`;
    const unsignedParams: Record<string, string> = {
      pid: snapshot.pid,
      type: order.payType,
      out_trade_no: order.id,
      notify_url: notifyUrl,
      return_url: returnUrl,
      name: order.name,
      money: formatAmountCentsToYuan(order.amountCents),
    };
    const sign = computeEzpayMd5Sign(unsignedParams, snapshot.merchantKey);
    const submitUrl = new URL("/submit.php", snapshot.gatewayOrigin);
    for (const key of Object.keys(unsignedParams).sort()) {
      submitUrl.searchParams.set(key, unsignedParams[key]);
    }
    submitUrl.searchParams.set("sign", sign);
    submitUrl.searchParams.set("sign_type", "MD5");
    return submitUrl.toString();
  }

  async function createOrder(
    session: SsoAuthenticatedSession,
    input: { packageId: string; payType: "alipay" | "wxpay"; requestId: string },
  ): Promise<{ order: SsoOrderView; checkoutUrl: string }> {
    if (session.tenant !== "coda") {
      throw Object.assign(new Error("仅 Coda Bot 账号支持积分充值"), { status: 403 });
    }
    const packageId = packageIdSchema.parse(input.packageId);
    const payType = payTypeSchema.parse(input.payType);
    const requestId = requestIdSchema.parse(input.requestId);
    return database.sql.begin(async tx => {
      const userRows = await tx`
        SELECT "id", "tenant", "status"
        FROM "users"
        WHERE "id" = ${session.userId}::uuid
        FOR UPDATE
      ` as { id: string; tenant: string; status: string }[];
      if (!userRows[0] || userRows[0].tenant !== "coda" || userRows[0].status !== "active") {
        throw Object.assign(new Error("账号状态异常，无法发起充值"), { status: 403 });
      }
      const live = await tx`SELECT "id" FROM "sessions" WHERE "id" = ${session.id} AND "userId" = ${session.userId}::uuid AND "tenant" = 'coda' AND "revoked" = false FOR UPDATE`;
      if (!live.length || session.expiresAt <= Date.now()) throw Object.assign(new Error("登录会话已失效"), { status: 401 });

      const existingRows = await tx`
        SELECT "id", "packageId", "amountCents"::text AS "amountCents", "points"::text AS "points",
               "expiryDays", "payType", "state", "channelTradeNo", "expiresAt", "paidAt", "createdAt", "checkoutUrl"
        FROM "orders"
        WHERE "userId" = ${session.userId}::uuid AND "requestId" = ${requestId}
        FOR UPDATE
      ` as {
        id: string;
        packageId: string | null;
        amountCents: string;
        points: string;
        expiryDays: number | null;
        payType: string;
        state: string;
        channelTradeNo: string | null;
        expiresAt: Date;
        paidAt: Date | null;
        createdAt: Date;
        checkoutUrl: string | null;
      }[];

      if (existingRows[0]) {
        const existing = existingRows[0];
        const existingPackageId = existing.packageId ? existing.packageId.toLowerCase() : null;
        if (existingPackageId !== packageId || existing.payType !== payType || !existing.checkoutUrl) {
          throw Object.assign(new Error("幂等请求参数冲突"), { status: 409 });
        }
        return {
          order: mapOrderView(existing),
          checkoutUrl: existing.checkoutUrl,
        };
      }

      const pendingRows = await tx`
        SELECT COUNT(*)::int AS "count", MIN("expiresAt") AS "earliestExpiresAt"
        FROM "orders"
        WHERE "userId" = ${session.userId}::uuid AND "state" = 'pending' AND "expiresAt" > now()
      ` as { count: number; earliestExpiresAt: Date | null }[];
      if ((pendingRows[0]?.count ?? 0) >= maxPendingOrdersPerUser) {
        const earliestMs = pendingRows[0]?.earliestExpiresAt ? pendingRows[0].earliestExpiresAt.getTime() : Date.now() + 60_000;
        const retryAfterSeconds = Math.max(1, Math.min(Math.ceil(orderExpiryMs / 1000), Math.ceil((earliestMs - Date.now()) / 1000)));
        throw Object.assign(new Error("待支付订单过多，请先完成支付或等待订单过期"), {
          status: 429,
          code: "too_many_pending_orders",
          retryAfterSeconds,
        });
      }

      const { snapshot } = await resolveActiveMerchant(tx);
      const pkgRows = await tx`
        SELECT "id", "name", "amountCents"::text AS "amountCents", "points"::text AS "points",
               "bonusPoints"::text AS "bonusPoints", "enabled"
        FROM "rechargePackages"
        WHERE "id" = ${packageId}::uuid
      ` as {
        id: string;
        name: string;
        amountCents: string;
        points: string;
        bonusPoints: string;
        enabled: boolean;
      }[];
      const pkg = pkgRows[0];
      if (!pkg || !pkg.enabled) {
        throw Object.assign(new Error("充值套餐不存在或已下架"), { status: 404 });
      }

      const amountCents = BigInt(pkg.amountCents);
      const basePoints = BigInt(pkg.points);
      const bonusPoints = BigInt(pkg.bonusPoints);
      const totalPoints = basePoints + bonusPoints;
      if (
        amountCents <= 0n ||
        amountCents > maxSupportedAmountCents ||
        basePoints <= 0n ||
        bonusPoints < 0n ||
        totalPoints <= 0n ||
        totalPoints > maxPostgresBigInt
      ) {
        throw Object.assign(new Error("充值套餐配置无效"), { status: 400 });
      }

      const expiryDays = await readCurrentExpiryDays(tx);
      const canonicalUserId = userRows[0].id.toLowerCase();
      const orderId = randomUUID().replace(/-/g, "").toLowerCase();
      const expiresAt = new Date(Date.now() + orderExpiryMs);
      const sealedMerchant = database.seal(snapshot, orderMerchantAad(orderId, canonicalUserId));
      const checkoutUrl = buildCheckoutUrl(snapshot, {
        id: orderId,
        payType,
        name: `Coda Bot 积分充值 - ${pkg.name}`.slice(0, 64),
        amountCents,
      });

      const inserted = await tx`
        INSERT INTO "orders" (
          "id", "userId", "packageId", "requestId", "amountCents", "points", "expiryDays",
          "payType", "state", "gatewayOrigin", "pid", "sealedMerchant", "checkoutUrl", "expiresAt"
        ) VALUES (
          ${orderId}, ${session.userId}::uuid, ${packageId}::uuid, ${requestId},
          ${amountCents.toString()}::bigint, ${totalPoints.toString()}::bigint, ${expiryDays},
          ${payType}, 'pending', ${snapshot.gatewayOrigin}, ${snapshot.pid},
          ${sealedMerchant}, ${checkoutUrl}, ${expiresAt}
        )
        RETURNING "id", "packageId", "amountCents"::text AS "amountCents", "points"::text AS "points",
                  "expiryDays", "payType", "state", "channelTradeNo", "expiresAt", "paidAt", "createdAt"
      ` as {
        id: string;
        packageId: string | null;
        amountCents: string;
        points: string;
        expiryDays: number | null;
        payType: string;
        state: string;
        channelTradeNo: string | null;
        expiresAt: Date;
        paidAt: Date | null;
        createdAt: Date;
      }[];

      return {
        order: mapOrderView(inserted[0]),
        checkoutUrl,
      };
    });
  }

  async function getOrderForUser(session: SsoAuthenticatedSession, orderId: string): Promise<SsoOrderView> {
    if (session.tenant !== "coda") {
      throw Object.assign(new Error("订单不存在"), { status: 404 });
    }
    const parsedId = orderIdSchema.safeParse(orderId.trim().toLowerCase());
    if (!parsedId.success) {
      throw Object.assign(new Error("订单不存在"), { status: 404 });
    }
    const rows = await database.sql`
      SELECT "id", "packageId", "amountCents"::text AS "amountCents", "points"::text AS "points",
             "expiryDays", "payType", "state", "channelTradeNo", "expiresAt", "paidAt", "createdAt"
      FROM "orders"
      WHERE "id" = ${parsedId.data} AND "userId" = ${session.userId}::uuid
    ` as {
      id: string;
      packageId: string | null;
      amountCents: string;
      points: string;
      expiryDays: number | null;
      payType: string;
      state: string;
      channelTradeNo: string | null;
      expiresAt: Date;
      paidAt: Date | null;
      createdAt: Date;
    }[];
    if (!rows[0]) {
      throw Object.assign(new Error("订单不存在"), { status: 404 });
    }
    return mapOrderView(rows[0]);
  }

  async function listOrdersForUser(session: SsoAuthenticatedSession, limit = 20): Promise<SsoOrderView[]> {
    if (session.tenant !== "coda") {
      throw Object.assign(new Error("仅 Coda Bot 账号支持查看充值订单"), { status: 403 });
    }
    const safeLimit = Math.min(Math.max(Math.trunc(limit) || 20, 1), 100);
    const rows = await database.sql`
      SELECT "id", "packageId", "amountCents"::text AS "amountCents", "points"::text AS "points",
             "expiryDays", "payType", "state", "channelTradeNo", "expiresAt", "paidAt", "createdAt"
      FROM "orders"
      WHERE "userId" = ${session.userId}::uuid
      ORDER BY "createdAt" DESC, "id" DESC
      LIMIT ${safeLimit}
    ` as {
      id: string;
      packageId: string | null;
      amountCents: string;
      points: string;
      expiryDays: number | null;
      payType: string;
      state: string;
      channelTradeNo: string | null;
      expiresAt: Date;
      paidAt: Date | null;
      createdAt: Date;
    }[];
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

  function resolveOrderMerchantSnapshot(orderRow: {
    id: string;
    userId: string;
    sealedMerchant: string | null;
  }): EzpayMerchantSnapshot | null {
    if (!orderRow.sealedMerchant) return null;
    try {
      return database.unseal<EzpayMerchantSnapshot>(
        orderRow.sealedMerchant,
        orderMerchantAad(orderRow.id, orderRow.userId.toLowerCase()),
      );
    } catch {
      return null;
    }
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
             "payType", "state", "channelTradeNo", "pid", "expiresAt"
      FROM "orders"
      WHERE "id" = ${params.orderId}
      FOR UPDATE
    ` as {
      id: string;
      userId: string;
      amountCents: string;
      points: string;
      payType: string;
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

    if (order.expiresAt.getTime() <= Date.now()) {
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

    await tx`SELECT pg_advisory_xact_lock(hashtext(${`ezpay_trade:${validChannelTradeNo}`}))`;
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
        ${`EZpay 充值入账 (${order.payType})`}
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

  async function notify(rawParams: Record<string, string>, ip: string): Promise<{ body: "success" | "fail"; outcome: string }> {
    const summary = sanitizeNotificationSummary(rawParams);
    const outTradeNoRaw = (rawParams.out_trade_no ?? "").trim().toLowerCase();
    const tradeNoRaw = (rawParams.trade_no ?? "").trim();
    const parsedOrderId = orderIdSchema.safeParse(outTradeNoRaw);
    const parsedTradeNo = tradeNoSchema.safeParse(tradeNoRaw);

    if (!parsedOrderId.success) {
      await recordNotificationAudit(database.sql, {
        orderId: outTradeNoRaw || "unknown",
        channelTradeNo: parsedTradeNo.success ? parsedTradeNo.data : null,
        verified: false,
        outcome: "invalid_order_id",
        summary,
        ip,
      });
      return { body: "fail", outcome: "invalid_order_id" };
    }

    const orderId = parsedOrderId.data;
    const preRows = await database.sql`
      SELECT "id", "userId", "pid", "sealedMerchant"
      FROM "orders"
      WHERE "id" = ${orderId}
    ` as {
      id: string;
      userId: string;
      pid: string | null;
      sealedMerchant: string | null;
    }[];
    const orderMeta = preRows[0];
    if (!orderMeta) {
      await recordNotificationAudit(database.sql, {
        orderId,
        channelTradeNo: parsedTradeNo.success ? parsedTradeNo.data : null,
        verified: false,
        outcome: "order_not_found",
        summary,
        ip,
      });
      return { body: "fail", outcome: "order_not_found" };
    }

    const merchant = resolveOrderMerchantSnapshot(orderMeta);
    if (!merchant || !verifyEzpayMd5Sign(rawParams, merchant.merchantKey)) {
      await recordNotificationAudit(database.sql, {
        orderId,
        channelTradeNo: parsedTradeNo.success ? parsedTradeNo.data : null,
        verified: false,
        outcome: "invalid_signature",
        summary,
        ip,
      });
      return { body: "fail", outcome: "invalid_signature" };
    }

    const notifiedPid = (rawParams.pid ?? "").trim();
    const notifiedType = (rawParams.type ?? "").trim();
    const notifiedStatus = (rawParams.trade_status ?? "").trim();
    const notifiedMoneyCents = parseYuanToAmountCents(rawParams.money ?? "");

    if (notifiedPid !== merchant.pid) {
      const result = await database.sql.begin(async tx =>
        settleOrderInTransaction(tx, {
          orderId,
          channelTradeNo: parsedTradeNo.success ? parsedTradeNo.data : null,
          notifiedAmountCents: notifiedMoneyCents,
          notifiedPid: notifiedPid || "missing_pid",
          notifiedPayType: notifiedType,
          tradeSuccess: notifiedStatus === "TRADE_SUCCESS",
          source: "notify",
          summary,
          ip,
        }),
      );
      return { body: result.accepted ? "success" : "fail", outcome: result.outcome };
    }

    const result = await database.sql.begin(async tx =>
      settleOrderInTransaction(tx, {
        orderId,
        channelTradeNo: parsedTradeNo.success ? parsedTradeNo.data : null,
        notifiedAmountCents: notifiedMoneyCents,
        notifiedPid,
        notifiedPayType: notifiedType,
        tradeSuccess: notifiedStatus === "TRADE_SUCCESS",
        source: "notify",
        summary,
        ip,
      }),
    );
    return { body: result.accepted ? "success" : "fail", outcome: result.outcome };
  }

  async function recordReconcileFailure(
    orderId: string,
    expiresAt: Date,
    category: string,
    detail: Record<string, string>,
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

      const isPastExpiry = locked[0].expiresAt.getTime() <= Date.now() || expiresAt.getTime() <= Date.now();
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

  async function reconcilePendingOrders(): Promise<{
    checked: number;
    settled: number;
    expired: number;
    disputed: number;
  }> {
    if (activeReconcilePromise) {
      return activeReconcilePromise as Promise<{
        checked: number;
        settled: number;
        expired: number;
        disputed: number;
      }>;
    }

    const run = async () => {
      const pendingRows = await database.sql`
        SELECT "id", "userId", "amountCents"::text AS "amountCents", "payType",
               "gatewayOrigin", "pid", "sealedMerchant", "expiresAt", "createdAt"
        FROM "orders"
        WHERE "state" = 'pending'
          AND "createdAt" <= now() - (${reconcileMinAgeSeconds} * interval '1 second')
        ORDER BY "updatedAt" ASC, "id" ASC
        LIMIT ${reconcileBatchSize}
      ` as {
        id: string;
        userId: string;
        amountCents: string;
        payType: string;
        gatewayOrigin: string | null;
        pid: string | null;
        sealedMerchant: string | null;
        expiresAt: Date;
        createdAt: Date;
      }[];

      let checked = 0;
      let settled = 0;
      let expired = 0;
      let disputed = 0;

      for (const row of pendingRows) {
        if (stopped) break;
        checked += 1;
        await database.sql`UPDATE "orders" SET "updatedAt" = now() WHERE "id" = ${row.id} AND "state" = 'pending'`;
        const merchant = resolveOrderMerchantSnapshot(row);

        if (!merchant) {
          if (await recordReconcileFailure(row.id, row.expiresAt, "missing_merchant_snapshot", { out_trade_no: row.id })) {
            disputed += 1;
          }
          continue;
        }

        let originUrlForOrder: URL;
        try {
          originUrlForOrder = assertHttpsOrLoopbackOrigin(merchant.gatewayOrigin, "EZpay 网关地址");
        } catch {
          if (await recordReconcileFailure(row.id, row.expiresAt, "invalid_gateway_origin", { out_trade_no: row.id })) {
            disputed += 1;
          }
          continue;
        }

        const safeFetch = customFetch ?? createSafeOutboundFetch([originUrlForOrder.origin]);
        const queryUrl = new URL("/api.php", originUrlForOrder.origin);
        queryUrl.searchParams.set("act", "order");
        queryUrl.searchParams.set("pid", merchant.pid);
        queryUrl.searchParams.set("key", merchant.merchantKey);
        queryUrl.searchParams.set("out_trade_no", row.id);

        let parsedOrder: z.infer<typeof ezpayOrderQuerySchema> | null = null;
        try {
          const response = await safeFetch(queryUrl.toString(), {
            method: "GET",
            headers: { Accept: "application/json" },
            redirect: "error",
            signal: AbortSignal.timeout(15000),
          });
          if (!response.ok) {
            await response.body?.cancel();
            if (
              await recordReconcileFailure(row.id, row.expiresAt, "http_status_error", {
                out_trade_no: row.id,
                http_status: String(response.status),
              })
            ) {
              disputed += 1;
            }
            continue;
          }
          const text = await readResponseTextLimited(response);
          const validated = ezpayOrderQuerySchema.safeParse(JSON.parse(text));
          if (!validated.success) {
            if (await recordReconcileFailure(row.id, row.expiresAt, "invalid_response_schema", { out_trade_no: row.id })) {
              disputed += 1;
            }
            continue;
          }
          parsedOrder = validated.data;
        } catch {
          if (await recordReconcileFailure(row.id, row.expiresAt, "transport_or_parse_error", { out_trade_no: row.id })) {
            disputed += 1;
          }
          continue;
        }

        if (parsedOrder.code === 1 && parsedOrder.status === 1) {
          const queriedOutTradeNo = (parsedOrder.out_trade_no ?? "").trim().toLowerCase();
          const queriedCents = parseYuanToAmountCents(parsedOrder.money ?? "");
          const queriedTradeNo = tradeNoSchema.safeParse((parsedOrder.trade_no ?? "").trim());
          const queriedPid = (parsedOrder.pid ?? "").trim();
          const queriedType = (parsedOrder.type ?? "").trim();
          const safeSummary = sanitizeNotificationSummary({
            pid: queriedPid,
            trade_no: (parsedOrder.trade_no ?? "").trim(),
            out_trade_no: queriedOutTradeNo,
            type: queriedType,
            money: (parsedOrder.money ?? "").trim(),
            trade_status: String(parsedOrder.status),
          });

          if (queriedOutTradeNo !== row.id) {
            await database.sql.begin(async tx => {
              const ownerRows = await tx`SELECT "userId" FROM "orders" WHERE "id" = ${row.id}` as { userId: string }[];
              if (!ownerRows[0]) return;
              await tx`SELECT "id" FROM "users" WHERE "id" = ${ownerRows[0].userId}::uuid FOR UPDATE`;
              const locked = await tx`SELECT "state" FROM "orders" WHERE "id" = ${row.id} FOR UPDATE` as { state: string }[];
              if (locked[0]?.state === "pending") {
                await tx`
                  UPDATE "orders"
                  SET "state" = 'disputed', "updatedAt" = now()
                  WHERE "id" = ${row.id} AND "state" = 'pending'
                `;
                await recordNotificationAudit(tx, {
                  orderId: row.id,
                  channelTradeNo: queriedTradeNo.success ? queriedTradeNo.data : null,
                  verified: true,
                  outcome: "disputed_order_id_mismatch",
                  summary: { ...safeSummary, source: "reconcile" },
                  ip: "reconcile",
                });
                disputed += 1;
              }
            });
            continue;
          }

          const res = await database.sql.begin(async tx =>
            settleOrderInTransaction(tx, {
              orderId: row.id,
              channelTradeNo: queriedTradeNo.success ? queriedTradeNo.data : null,
              notifiedAmountCents: queriedCents,
              notifiedPid: queriedPid || "missing_pid",
              notifiedPayType: queriedType || "missing_type",
              tradeSuccess: true,
              source: "reconcile",
              summary: safeSummary,
              ip: "reconcile",
            }),
          );
          if (res.accepted) settled += 1;
          else if (res.outcome.startsWith("disputed")) disputed += 1;
        } else if (
          (parsedOrder.code === 1 && parsedOrder.status === 0) ||
          (parsedOrder.code === -1 && parsedOrder.status === undefined)
        ) {
          const queriedOutTradeNo = (parsedOrder.out_trade_no ?? "").trim().toLowerCase();
          if (queriedOutTradeNo && queriedOutTradeNo !== row.id) {
            if (await recordReconcileFailure(row.id, row.expiresAt, "unpaid_order_id_mismatch", { out_trade_no: row.id })) {
              disputed += 1;
            }
            continue;
          }
          if (row.expiresAt.getTime() <= Date.now()) {
            const updated = await database.sql`
              UPDATE "orders"
              SET "state" = 'expired', "updatedAt" = now()
              WHERE "id" = ${row.id} AND "state" = 'pending' AND "expiresAt" <= now()
              RETURNING "id"
            ` as { id: string }[];
            if (updated[0]) expired += 1;
          }
        } else {
          if (
            await recordReconcileFailure(row.id, row.expiresAt, "gateway_query_rejected", {
              out_trade_no: row.id,
              code: String(parsedOrder.code),
              status: parsedOrder.status !== undefined ? String(parsedOrder.status) : "missing",
            })
          ) {
            disputed += 1;
          }
        }
      }

      return { checked, settled, expired, disputed };
    };

    const promise = run().finally(() => {
      if (activeReconcilePromise === promise) {
        activeReconcilePromise = null;
      }
    });
    activeReconcilePromise = promise;
    return promise;
  }

  async function stopReconcileLoop() {
    stopped = true;
    if (activeReconcilePromise) {
      await activeReconcilePromise.catch(() => {});
    }
  }

  return {
    readConfig,
    saveConfig,
    listPackages,
    createOrder,
    getOrderForUser,
    listOrdersForUser,
    notify,
    auditRejectedNotification,
    reconcilePendingOrders,
    stopReconcileLoop,
  };
}

export type SsoPayments = ReturnType<typeof createSsoPayments>;
