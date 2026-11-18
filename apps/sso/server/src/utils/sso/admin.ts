import type { SsoBilling } from "@coda/sso-data/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import type { SsoPayments } from "@/utils/sso/pay";
import type { SsoSites } from "@coda/sso-data/sites";
import { billingGroupDeleteSchema, channelSyncSchema, clientSaveSchema, pricingSourceActionSchema, sectionSchema, ssoAdminSections, type SsoAdminSection } from "@/utils/sso/adminSchemas";
import type { AdminContext } from "@/utils/sso/adminContext";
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
import { saveGroupPolicy } from "@/utils/sso/adminGroupPolicies";
import { saveSiteModel, saveSiteSettings } from "@/utils/sso/adminSiteDeclarations";
import { saveSiteGroup } from "@/utils/sso/adminSiteGroups";
import { readPendingModels, readSitePendingModels } from "@/utils/sso/adminModelRegistration";
import { capabilityDriftSyncSchema, prepareCapabilityDriftSync, readCapabilityDrifts } from "@/utils/sso/adminCapabilityDrift";

export { ssoAdminSections, type SsoAdminSection };

// 组装管理后台各功能模块；save 只在短事务中完成数据库校验与落库，外部网络同步与分组密钥签发均在事务外执行并通过 CAS 发布。
export function createSsoAdmin({
  database,
  sites,
  payments,
  billing,
}: {
  database: SsoDatabase;
  sites: SsoSites;
  payments: SsoPayments;
  billing: SsoBilling;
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

    // 上游能力变化的直接同步：站点公开定价在事务外读取，事务内按数据库重新比对后写入后台声明。
    const driftSync = section === "models" ? capabilityDriftSyncSchema.safeParse(rawInput) : undefined;
    if (driftSync?.success) {
      // 先核验管理员再访问外部站点，非管理员请求不触发出站读取。
      await verifyAdminActor(sql, session, false);
      const applyDriftSync = await prepareCapabilityDriftSync(ctx, driftSync.data);
      return sql.begin(async tx => {
        await lockAdminWrite(tx);
        const { actorId } = await verifyAdminActor(tx, session, true);
        return applyDriftSync(tx, actorId, ip);
      });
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
        case "siteModels": return saveSiteModel(ctx, tx, input);
        case "groups": return isGroupDelete ? deleteGroup(tx, input) : saveGroups(tx, {
          ...input,
          requestGroupKeyProvision: info => { pendingGroupKeyProvision = info; },
        });
        case "channels": return saveChannels(tx, {
          ...input,
          requestCatalogSync: (channelId, id) => { pendingCatalogSync = { channelId, actorId: id }; },
        });
        case "groupPolicies": return saveGroupPolicy(tx, input);
        case "siteSettings": return saveSiteSettings(ctx, tx, input);
        case "siteGroups": return saveSiteGroup(tx, input);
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

  // 能力声明尚未显式登记的模型（全部类型），供后台打开时与同步后弹窗提醒。
  async function readPendingModelsForAdmin(session: SsoAuthenticatedSession) {
    await verifyAdminActor(sql, session, false);
    const [codaItems, siteItems, drifts] = await Promise.all([readPendingModels(sql), readSitePendingModels(ctx), readCapabilityDrifts(ctx)]);
    return { items: [...codaItems, ...siteItems], drifts };
  }

  return {
    sections: ssoAdminSections,
    read,
    readPendingModels: readPendingModelsForAdmin,
    save,
    syncChannelCatalog,
    syncDefaultPricingSource,
    runPricingSyncIfDue,
  };
}

export type SsoAdmin = ReturnType<typeof createSsoAdmin>;
