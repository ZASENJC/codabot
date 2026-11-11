-- DeepSeek 限时活动配置：Coda 指定模型折扣（如 deepseek-flash 八折）与双站点指定分组调用返利。
CREATE TABLE IF NOT EXISTS "deepseekPromoConfig" (
  "id" INTEGER PRIMARY KEY DEFAULT 1 CHECK ("id" = 1),
  "enabled" BOOLEAN NOT NULL DEFAULT false,
  "startsAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "endsAt" TIMESTAMPTZ NOT NULL DEFAULT (now() + interval '14 days'),
  "codaEnabled" BOOLEAN NOT NULL DEFAULT true,
  "codaModelIds" JSONB NOT NULL DEFAULT '["deepseek-flash"]'::jsonb,
  "codaDiscountBps" INTEGER NOT NULL DEFAULT 8000 CHECK ("codaDiscountBps" > 0 AND "codaDiscountBps" <= 10000),
  "siteAEnabled" BOOLEAN NOT NULL DEFAULT true,
  "siteAGroupId" TEXT NOT NULL DEFAULT 'DeepSeek-MIX' CHECK (length("siteAGroupId") <= 128),
  "siteBEnabled" BOOLEAN NOT NULL DEFAULT true,
  "siteBGroupId" TEXT NOT NULL DEFAULT '国模 | DeepSeek Flash' CHECK (length("siteBGroupId") <= 128),
  "rebateBps" INTEGER NOT NULL DEFAULT 2000 CHECK ("rebateBps" > 0 AND "rebateBps" <= 10000),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT "deepseekPromoWindowCheck" CHECK ("endsAt" > "startsAt")
);

INSERT INTO "deepseekPromoConfig" ("id") VALUES (1) ON CONFLICT ("id") DO NOTHING;

-- 站点账号到 Coda 受益账号的 1 对 1 返利关联（仅用于促销赠分归属，不参与认证或授权）。
CREATE TABLE IF NOT EXISTS "siteCodaLinks" (
  "siteUserId" UUID PRIMARY KEY REFERENCES "users"("id") ON DELETE CASCADE,
  "siteTenant" TEXT NOT NULL CHECK ("siteTenant" IN ('siteA', 'siteB')),
  "siteUsername" TEXT NOT NULL CHECK (length("siteUsername") BETWEEN 1 AND 128),
  "codaUserId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT "siteCodaLinksUniquePerTenant" UNIQUE ("codaUserId", "siteTenant"),
  CONSTRAINT "siteCodaLinksDistinctUsers" CHECK ("siteUserId" <> "codaUserId")
);

CREATE INDEX IF NOT EXISTS "siteCodaLinksCodaIdx" ON "siteCodaLinks" ("codaUserId");

-- 站点用量返利入账记录（按 usageId 唯一幂等，仅由 SSO 服务端后台任务读写）。
CREATE TABLE IF NOT EXISTS "siteRebates" (
  "usageId" UUID PRIMARY KEY REFERENCES "usage"("id") ON DELETE CASCADE,
  "siteUserId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "siteTenant" TEXT NOT NULL CHECK ("siteTenant" IN ('siteA', 'siteB')),
  "codaUserId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "modelId" TEXT NOT NULL,
  "groupId" TEXT NOT NULL,
  "estimatedSiteQuota" BIGINT NOT NULL CHECK ("estimatedSiteQuota" >= 0),
  "rebateBps" INTEGER NOT NULL CHECK ("rebateBps" >= 0 AND "rebateBps" <= 10000),
  "rebateQuota" BIGINT NOT NULL CHECK ("rebateQuota" >= 0),
  "status" TEXT NOT NULL CHECK ("status" IN ('credited', 'skipped')),
  "skipReason" TEXT,
  "ledgerId" UUID REFERENCES "ledger"("id") ON DELETE SET NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS "siteRebatesCodaCreatedIdx" ON "siteRebates" ("codaUserId", "createdAt" DESC);
CREATE INDEX IF NOT EXISTS "siteRebatesSiteCreatedIdx" ON "siteRebates" ("siteUserId", "createdAt" DESC);
CREATE INDEX IF NOT EXISTS "usageSiteSucceededTextCreatedIdx"
  ON "usage" ("createdAt")
  WHERE "tenant" IN ('siteA', 'siteB') AND "state" = 'succeeded' AND "mediaType" = 'text';

-- 网关仅读取 Coda 侧折扣列用于展示与预扣快照，不接触站点关联表与返利流水表。
GRANT SELECT ("id", "enabled", "startsAt", "endsAt", "codaEnabled", "codaModelIds", "codaDiscountBps") ON "deepseekPromoConfig" TO "codaGateway";
