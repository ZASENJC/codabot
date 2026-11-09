import type { z } from "zod";
import type { SsoBilling } from "@coda/sso-data/billing";
import type { SsoDatabase } from "@/utils/sso/database";
import type { SsoPayments } from "@/utils/sso/pay";
import type { SsoSites } from "@coda/sso-data/sites";
import type { clientSaveSchema } from "@/utils/sso/adminSchemas";

// 管理后台各模块共用的运行上下文与写入参数。
export type AdminContext = {
  database: SsoDatabase;
  sites: SsoSites;
  payments: SsoPayments;
  billing: SsoBilling;
  sql: SsoDatabase["sql"];
};

export type AdminSaveInput = { actorId: string; actorRole: "admin" | "root"; rawInput: unknown; ip: string };

export type AdminChannelSaveInput = AdminSaveInput & {
  // 渠道保存后需要在事务外触发该渠道目录刷新与分组密钥签发时登记。
  requestCatalogSync(channelId: string, actorId: string): void;
};

export type AdminGroupSaveInput = AdminSaveInput & {
  // 分组保存后需要在事务外触发固定分组密钥签发时登记。
  requestGroupKeyProvision(info: { groupId: string; sampleModelId: string }): void;
};

export type AdminClientSaveInput = AdminSaveInput & { preParsedClient: z.infer<typeof clientSaveSchema> | undefined };
