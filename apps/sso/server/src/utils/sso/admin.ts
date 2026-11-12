import type { SsoBilling } from "@coda/sso-data/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import type { SsoPayments } from "@/utils/sso/pay";
import type { SsoSites } from "@coda/sso-data/sites";
import { billingGroupDeleteSchema, channelSyncSchema, clientSaveSchema, deepseekPromoSaveSchema, pricingSourceActionSchema, sectionSchema, ssoAdminSections, type SsoAdminSection } from "@/utils/sso/adminSchemas";
import type { AdminContext, AdminSaveInput } from "@/utils/sso/adminContext";
import { writeAudit } from "@/utils/sso/adminActor";
import type { SsoSiteRebates } from "@/utils/sso/siteRebates";
import { verifyAdminActor } from "@/utils/sso/adminActor";
import { readPricingSyncSummary } from "@/utils/sso/adminCatalog";
import { createAdminPricingSync } from "@/utils/sso/adminPricingSync";
import { createAdminGroups } from "@/utils/sso/adminGroups";
import { createAdminRead } from "@/utils/sso/adminRead";
import { createAdminSaveAccounts } from "@/utils/sso/adminSaveAccounts";
import { createAdminSaveChannels } from "@/utils/sso/adminSaveChannels";
import { createAdminSaveSettings } from "@/utils/sso/adminSaveSettings";
import { createAdminSavePayments } from "@/utils/sso/adminSavePayments";
import { lockAdminWrite } from "@/utils/sso/adminSyncShared";
import { saveSiteGroup } from "@/utils/sso/adminSiteGroups";

export { ssoAdminSections, type SsoAdminSection };

// 组装管理后台各功能模块；save 只在短事务中完成数据库校验与落库，外部网络同步与分组密钥签发均在事务外执行并通过 CAS 发布。
export function createSsoAdmin({
  database,
  sites,
  payments,
  billing,
  siteRebates,
}: {
  database: SsoDatabase;
  sites: SsoSites;
  payments: SsoPayments;
  billing: SsoBilling;
  siteRebates: SsoSiteRebates;
}) {
  const sql = database.sql;
  const ctx: AdminContext = { database, sites, payments, billing, sql };
  const pricingSync = createAdminPricingSync(ctx);
  const {
    provisionBillingGroupKey,
    syncChannelCatalog,
    syncDefaultPricingSource,
    runPricingSyncIfDue,
  } = pricingSync;
  const { read } = createAdminRead(ctx);
  const { readGroupItem, saveGroups, deleteGroup } = createAdminGroups(ctx, pricingSync);
  const { saveUsage, saveUsers, savePoints, savePackages } = createAdminSaveAccounts(ctx);
  const {
    readChannelItem,
    saveChannelCatalogAction,
    savePricingAction,
    saveModels,
    saveChannels,
  } = createAdminSaveChannels(ctx, pricingSync);
  const { saveMail, saveTurnstile, saveRegistration, saveRelay, savePayment, saveClients } = createAdminSaveSettings(ctx);
  const { saveRechargeOptions, saveAlipay, saveWechatPay, saveStripe } = createAdminSavePayments(database);

  type DeepseekPromoRow = {
    enabled: boolean;
    startsAt: Date;
    endsAt: Date;
    codaEnabled: boolean;
    codaModelIds: unknown;
    codaDiscountBps: number;
    siteAEnabled: boolean;
    siteAGroupId: string;
    siteBEnabled: boolean;
    siteBGroupId: string;
    rebateBps: number;
    updatedAt: Date;
  };

  function deepseekPromoView(row: DeepseekPromoRow) {
    return {
      enabled: row.enabled,
      startsAt: row.startsAt.toISOString(),
      endsAt: row.endsAt.toISOString(),
      codaEnabled: row.codaEnabled,
      codaModelIds: Array.isArray(row.codaModelIds)
        ? row.codaModelIds.filter((id): id is string => typeof id === "string" && id.trim().length > 0)
        : [],
      codaDiscountBps: Number(row.codaDiscountBps),
      siteAEnabled: row.siteAEnabled,
      siteAGroupId: row.siteAGroupId,
      siteBEnabled: row.siteBEnabled,
      siteBGroupId: row.siteBGroupId,
      rebateBps: Number(row.rebateBps),
      updatedAt: row.updatedAt.toISOString(),
    };
  }

  async function saveDeepseekPromo(tx: SsoDatabase["sql"], { actorId, rawInput, ip }: AdminSaveInput) {
    const input = deepseekPromoSaveSchema.parse(rawInput);
    const existingRows = await tx`
      SELECT "enabled", "startsAt", "endsAt", "codaEnabled", "codaModelIds", "codaDiscountBps",
             "siteAEnabled", "siteAGroupId", "siteBEnabled", "siteBGroupId", "rebateBps", "updatedAt"
      FROM "deepseekPromoConfig"
      WHERE "id" = 1
      FOR UPDATE
    ` as DeepseekPromoRow[];
    const existing = existingRows[0] ?? null;
    const startsAt = new Date(input.startsAt);
    const endsAt = new Date(input.endsAt);
    const updatedRows = await tx`
      INSERT INTO "deepseekPromoConfig" (
        "id", "enabled", "startsAt", "endsAt", "codaEnabled", "codaModelIds", "codaDiscountBps",
        "siteAEnabled", "siteAGroupId", "siteBEnabled", "siteBGroupId", "rebateBps", "updatedAt"
      ) VALUES (
        1, ${input.enabled}, ${startsAt}, ${endsAt}, ${input.codaEnabled}, ${input.codaModelIds}::jsonb,
        ${input.codaDiscountBps}, ${input.siteAEnabled}, ${input.siteAGroupId}, ${input.siteBEnabled},
        ${input.siteBGroupId}, ${input.rebateBps}, now()
      )
      ON CONFLICT ("id") DO UPDATE SET
        "enabled" = EXCLUDED."enabled",
        "startsAt" = EXCLUDED."startsAt",
        "endsAt" = EXCLUDED."endsAt",
        "codaEnabled" = EXCLUDED."codaEnabled",
        "codaModelIds" = EXCLUDED."codaModelIds",
        "codaDiscountBps" = EXCLUDED."codaDiscountBps",
        "siteAEnabled" = EXCLUDED."siteAEnabled",
        "siteAGroupId" = EXCLUDED."siteAGroupId",
        "siteBEnabled" = EXCLUDED."siteBEnabled",
        "siteBGroupId" = EXCLUDED."siteBGroupId",
        "rebateBps" = EXCLUDED."rebateBps",
        "updatedAt" = now()
      RETURNING "enabled", "startsAt", "endsAt", "codaEnabled", "codaModelIds", "codaDiscountBps",
                "siteAEnabled", "siteAGroupId", "siteBEnabled", "siteBGroupId", "rebateBps", "updatedAt"
    ` as DeepseekPromoRow[];
    const after = deepseekPromoView(updatedRows[0]!);
    await writeAudit(tx, {
      actorId,
      targetType: "deepseekPromoConfig",
      targetId: "1",
      beforeSummary: existing ? deepseekPromoView(existing) : null,
      afterSummary: after,
      ip,
    });
    return after;
  }

  async function save(
    session: SsoAuthenticatedSession,
    rawSection: string,
    rawInput: unknown,
    ip = "unknown",
  ) {
    const sectionParsed = sectionSchema.safeParse(rawSection);
    if (!sectionParsed.success) {
      throw Object.assign(new Error("不支持的管理后台模块"), { status: 404 });
    }
    const section = sectionParsed.data;
    if (
      section === "orders" ||
      section === "ledger" ||
      section === "audit" ||
      section === "payNotifications"
    ) {
      throw Object.assign(new Error("该审计或流水模块为只读，不支持直接修改"), { status: 405 });
    }

    const parsedPricingAction = (section === "channels" || section === "models")
      ? pricingSourceActionSchema.safeParse(rawInput)
      : undefined;
    const pricingAction = parsedPricingAction?.success ? parsedPricingAction.data : null;
    if (pricingAction) {
      return savePricingAction(session, pricingAction, ip);
    }

    const parsedChannelSync = section === "channels" ? channelSyncSchema.safeParse(rawInput) : undefined;
    const channelSync = parsedChannelSync?.success ? parsedChannelSync.data : null;
    if (channelSync) {
      return saveChannelCatalogAction(session, channelSync, ip);
    }

    const isGroupDelete = section === "groups" && billingGroupDeleteSchema.safeParse(rawInput).success;
    const preParsedClient = section === "clients" ? clientSaveSchema.parse(rawInput) : undefined;

    let pendingCatalogSync: { channelId: string; actorId: string } | null = null;
    let pendingGroupKeyProvision: { groupId: string; sampleModelId: string } | null = null;
    let pendingPromoReconcile = false;

    const txResult = await sql.begin(async tx => {
      await lockAdminWrite(tx);
      if (preParsedClient) {
        // 死锁约束：令牌路径的加锁顺序是客户端行 FOR SHARE → sessions → 授权码 → 刷新令牌；
        // 管理端修改客户端时必须在锁操作者用户行与会话行之前取得客户端行 FOR UPDATE，
        // 否则会与同一管理员 sid 的令牌刷新互相等待。新客户端（行不存在）由 ssoAdmin:write 串行化。
        await tx`SELECT "clientId" FROM "oidcClients" WHERE "clientId" = ${preParsedClient.clientId} FOR UPDATE`;
      }
      const { actorId, role: actorRole } = await verifyAdminActor(tx, session, true);

      const input = { actorId, actorRole, rawInput, ip };
      switch (section) {
        case "usage": return saveUsage(tx, input);
        case "users": return saveUsers(tx, input);
        case "points": return savePoints(tx, input);
        case "packages": return savePackages(tx, input);
        case "models": return saveModels(tx, input);
        case "groups": return isGroupDelete ? deleteGroup(tx, input) : saveGroups(tx, {
          ...input,
          requestGroupKeyProvision: info => { pendingGroupKeyProvision = info; },
        });
        case "channels": return saveChannels(tx, {
          ...input,
          requestCatalogSync: (channelId, id) => { pendingCatalogSync = { channelId, actorId: id }; },
        });
        case "siteGroups": return saveSiteGroup(tx, input);
        case "deepseekPromo": {
          const saved = await saveDeepseekPromo(tx, input);
          pendingPromoReconcile = saved.enabled;
          return saved;
        }
        case "mail": return saveMail(tx, input);
        case "turnstile": return saveTurnstile(tx, input);
        case "registration": return saveRegistration(tx, input);
        case "relay": return saveRelay(tx, input);
        case "payment": return savePayment(tx, input);
        case "rechargeOptions": return saveRechargeOptions(tx, input);
        case "payAlipay": return saveAlipay(tx, input);
        case "payWechat": return saveWechatPay(tx, input);
        case "payStripe": return saveStripe(tx, input);
        case "clients": return saveClients(tx, { ...input, preParsedClient });
      }
    });

    if (pendingPromoReconcile) {
      pendingPromoReconcile = false;
      void siteRebates.reconcilePendingSiteRebates().catch(() => {});
    }

    if (pendingCatalogSync !== null) {
      const target: { channelId: string; actorId: string } = pendingCatalogSync;
      await syncChannelCatalog(target.channelId, {
        force: true,
        throwOnBusy: false,
        actorId: target.actorId,
        session,
        ip,
      });
    }

    if (pendingGroupKeyProvision !== null) {
      const target: { groupId: string; sampleModelId: string } = pendingGroupKeyProvision;
      await provisionBillingGroupKey(target.groupId, {
        sampleModelId: target.sampleModelId,
        throwOnBusy: false,
      });
      const updatedGroup = await readGroupItem(target.groupId);
      return updatedGroup ?? txResult;
    }

    if (section === "channels") {
      const saved = txResult as Record<string, unknown> & { id: string };
      const [channelItem, summary] = await Promise.all([readChannelItem(saved.id), readPricingSyncSummary(sql)]);
      return {
        ...(channelItem ?? saved),
        ...(channelItem ? { channel: channelItem } : {}),
        pricingSync: summary,
      };
    }
    return txResult;
  }

  return {
    sections: ssoAdminSections,
    read,
    save,
    syncChannelCatalog,
    syncDefaultPricingSource,
    runPricingSyncIfDue,
  };
}

export type SsoAdmin = ReturnType<typeof createSsoAdmin>;
