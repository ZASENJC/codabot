import type { z } from "zod";
import type { SsoBilling } from "@coda/sso-data/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoPayments } from "@/utils/sso/pay";
import type { SsoSites } from "@coda/sso-data/sites";
import type { channelSyncSchema, clientSaveSchema } from "@/utils/sso/adminSchemas";
import type { AdminPricingSync } from "@/utils/sso/adminPricingSync";

// 管理后台各模块共用的运行上下文与写入参数。
export type AdminContext = {
  database: SsoDatabase;
  sites: SsoSites;
  payments: SsoPayments;
  billing: SsoBilling;
  sql: SsoDatabase["sql"];
};

export type AdminSaveInput = { actorId: string; rawInput: unknown; ip: string };

export type AdminChannelSaveInput = AdminSaveInput & {
  channelSync: z.infer<typeof channelSyncSchema> | null;
  channelCatalogResult: Awaited<ReturnType<AdminPricingSync["readChannelCatalog"]>> | null;
  // 渠道保存后需要触发全局定价同步时登记操作者。
  requestAutoSync(actorId: string): void;
};

export type AdminClientSaveInput = AdminSaveInput & { preParsedClient: z.infer<typeof clientSaveSchema> | undefined };
