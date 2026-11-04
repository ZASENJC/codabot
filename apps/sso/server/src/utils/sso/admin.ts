import type { SsoBilling } from "@coda/sso-data/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import type { SsoPayments } from "@/utils/sso/pay";
import type { SsoSites } from "@coda/sso-data/sites";
import { channelSyncSchema, clientSaveSchema, pricingSourceActionSchema, sectionSchema, ssoAdminSections, type SsoAdminSection } from "@/utils/sso/adminSchemas";
import type { AdminContext } from "@/utils/sso/adminContext";
import { verifyAdminActor } from "@/utils/sso/adminActor";
import { createAdminPricingSync } from "@/utils/sso/adminPricingSync";
import { createAdminRead } from "@/utils/sso/adminRead";
import { createAdminSaveAccounts } from "@/utils/sso/adminSaveAccounts";
import { createAdminSaveChannels } from "@/utils/sso/adminSaveChannels";
import { createAdminSaveSettings } from "@/utils/sso/adminSaveSettings";

export { ssoAdminSections, type SsoAdminSection };

// 组装管理后台各功能模块；save 只负责分发与全局写锁，对外返回的方法与拆分前一致。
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
  const { readChannelCatalog, syncDefaultPricingSource } = pricingSync;
  const { read } = createAdminRead(ctx);
  const { saveUsage, saveUsers, savePoints, savePackages } = createAdminSaveAccounts(ctx);
  const { savePricingAction, saveModels, saveChannels } = createAdminSaveChannels(ctx, pricingSync);
  const { saveMail, saveTurnstile, saveRegistration, saveRelay, savePayment, saveClients } = createAdminSaveSettings(ctx);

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

    if (pricingAction) return savePricingAction(session, pricingAction, ip);

    const parsedChannelSync = section === "channels" ? channelSyncSchema.safeParse(rawInput) : undefined;
    const channelSync = parsedChannelSync?.success ? parsedChannelSync.data : null;
    const channelCatalogResult = channelSync ? await readChannelCatalog(session, channelSync) : null;
    if (channelSync?.action === "preview") return channelCatalogResult?.preview;

    const preParsedClient = section === "clients" ? clientSaveSchema.parse(rawInput) : undefined;

    let triggerAutoSyncActorId = "";

    const txResult = await sql.begin(async tx => {
      await tx`SELECT pg_advisory_xact_lock(hashtext('ssoAdmin:write'))`;
      if (preParsedClient) {
        // 死锁约束：令牌路径的加锁顺序是客户端行 FOR SHARE → sessions → 授权码 → 刷新令牌；
        // 管理端修改客户端时必须在锁操作者用户行与会话行之前取得客户端行 FOR UPDATE，
        // 否则会与同一管理员 sid 的令牌刷新互相等待。新客户端（行不存在）由 ssoAdmin:write 串行化。
        await tx`SELECT "clientId" FROM "oidcClients" WHERE "clientId" = ${preParsedClient.clientId} FOR UPDATE`;
      }
      const { actorId } = await verifyAdminActor(tx, session, true);

      const input = { actorId, rawInput, ip };
      switch (section) {
        case "usage": return saveUsage(tx, input);
        case "users": return saveUsers(tx, input);
        case "points": return savePoints(tx, input);
        case "packages": return savePackages(tx, input);
        case "models": return saveModels(tx, input);
        case "channels": return saveChannels(tx, { ...input, channelSync, channelCatalogResult, requestAutoSync: id => { triggerAutoSyncActorId = id; } });
        case "mail": return saveMail(tx, input);
        case "turnstile": return saveTurnstile(tx, input);
        case "registration": return saveRegistration(tx, input);
        case "relay": return saveRelay(tx, input);
        case "payment": return savePayment(tx, input);
        case "clients": return saveClients(tx, { ...input, preParsedClient });
      }
    });

    if (triggerAutoSyncActorId) {
      const pricingSync = await syncDefaultPricingSource({
        force: true,
        actorId: triggerAutoSyncActorId,
        session,
        ip,
      });
      return { ...(txResult as Record<string, unknown>), pricingSync };
    }

    return txResult;
  }

  return {
    sections: ssoAdminSections,
    read,
    save,
    syncDefaultPricingSource,
    runPricingSyncIfDue: () => syncDefaultPricingSource({ force: false }),
  };
}

export type SsoAdmin = ReturnType<typeof createSsoAdmin>;
