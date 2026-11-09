-- 独立分组倍率计费与每渠道持久目录快照。
CREATE TABLE IF NOT EXISTS "channelCatalogs" (
  "channelId" UUID PRIMARY KEY REFERENCES "channels"("id") ON DELETE CASCADE,
  "catalog" JSONB,
  "sourceRevision" BIGINT NOT NULL DEFAULT 1 CHECK ("sourceRevision" >= 1),
  "syncStatus" TEXT NOT NULL DEFAULT 'idle' CHECK ("syncStatus" IN ('idle', 'synced', 'stale', 'error', 'sourceInvalid', 'disabled')),
  "lastAttemptAt" TIMESTAMPTZ,
  "lastSuccessAt" TIMESTAMPTZ,
  "lastError" TEXT,
  "lockToken" UUID,
  "lockUntil" TIMESTAMPTZ,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO "channelCatalogs" ("channelId", "syncStatus", "lastError")
SELECT "id",
       CASE
         WHEN NOT "enabled" THEN 'disabled'
         WHEN "sealedAccessToken" IS NULL THEN 'sourceInvalid'
         ELSE 'idle'
       END,
       CASE
         WHEN "enabled" AND "sealedAccessToken" IS NULL THEN '渠道未配置系统访问令牌'
         ELSE NULL
       END
FROM "channels"
ON CONFLICT ("channelId") DO NOTHING;

ALTER TABLE "channels"
  ALTER COLUMN "sealedApiKey" DROP NOT NULL,
  ALTER COLUMN "models" SET DEFAULT '[]'::jsonb;

ALTER TABLE "billingGroups"
  ADD COLUMN IF NOT EXISTS "ratio" DOUBLE PRECISION DEFAULT 1
    CHECK ("ratio" IS NULL OR ("ratio" > 0 AND "ratio" <= 1000)),
  ADD COLUMN IF NOT EXISTS "sourceChannelId" UUID REFERENCES "channels"("id") ON DELETE SET NULL,
  ADD COLUMN IF NOT EXISTS "upstreamGroupId" TEXT CHECK ("upstreamGroupId" IS NULL OR length("upstreamGroupId") BETWEEN 1 AND 128),
  ADD COLUMN IF NOT EXISTS "sealedApiKey" TEXT,
  ADD COLUMN IF NOT EXISTS "credentialRevision" BIGINT,
  ADD COLUMN IF NOT EXISTS "bindingRevision" BIGINT NOT NULL DEFAULT 1 CHECK ("bindingRevision" >= 1),
  ADD COLUMN IF NOT EXISTS "syncStatus" TEXT NOT NULL DEFAULT 'idle' CHECK ("syncStatus" IN ('idle', 'synced', 'stale', 'error', 'sourceInvalid')),
  ADD COLUMN IF NOT EXISTS "syncError" TEXT,
  ADD COLUMN IF NOT EXISTS "conflictModelIds" JSONB NOT NULL DEFAULT '[]'::jsonb,
  ADD COLUMN IF NOT EXISTS "lockToken" UUID,
  ADD COLUMN IF NOT EXISTS "lockUntil" TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS "billingGroupsSourceIdx"
  ON "billingGroups" ("sourceChannelId", "upstreamGroupId");

-- 既有 modelPrices 若对同一 billingGroupId 的全部历史倍率均有效且唯一一致，才保留为该组初始倍率并绑定来源；
-- 任一缺失/无效/不一致都不猜测：ratio 置 NULL 且保持未绑定待配置，由管理员在编辑表单中明确填写正数倍率。
WITH "groupRatioStats" AS (
  SELECT "billingGroupId" AS "groupId",
         COUNT(*) AS "modelCount",
         COUNT(*) FILTER (WHERE "pricingGroupRatio" IS NOT NULL
                            AND "pricingGroupRatio" > 0
                            AND "pricingGroupRatio" <= 1000) AS "validCount",
         COUNT(DISTINCT "pricingGroupRatio") FILTER (WHERE "pricingGroupRatio" IS NOT NULL
                            AND "pricingGroupRatio" > 0
                            AND "pricingGroupRatio" <= 1000) AS "ratioCount",
         MIN("pricingGroupRatio") FILTER (WHERE "pricingGroupRatio" IS NOT NULL
                            AND "pricingGroupRatio" > 0
                            AND "pricingGroupRatio" <= 1000) AS "singleRatio"
  FROM "modelPrices"
  WHERE "billingGroupId" IS NOT NULL
  GROUP BY "billingGroupId"
),
"sourceStats" AS (
  SELECT "groupId",
         COUNT(*) AS "sourceCount",
         (ARRAY_AGG("sourceChannelId"))[1] AS "sourceChannelId",
         (ARRAY_AGG("upstreamGroupId"))[1] AS "upstreamGroupId"
  FROM "billingGroupSources"
  GROUP BY "groupId"
),
"pairOwnerStats" AS (
  SELECT "sourceChannelId", "upstreamGroupId", COUNT(DISTINCT "groupId") AS "ownerCount"
  FROM "billingGroupSources"
  GROUP BY "sourceChannelId", "upstreamGroupId"
)
UPDATE "billingGroups" bg
SET "ratio" = CASE
      WHEN gr."modelCount" > 0 AND gr."validCount" = gr."modelCount" AND gr."ratioCount" = 1
        THEN gr."singleRatio"
      ELSE NULL
    END,
    "sourceChannelId" = CASE
      WHEN COALESCE(ss."sourceCount", 0) = 1
        AND COALESCE(po."ownerCount", 0) = 1
        AND gr."modelCount" > 0
        AND gr."validCount" = gr."modelCount"
        AND gr."ratioCount" = 1
      THEN ss."sourceChannelId"
      ELSE NULL
    END,
    "upstreamGroupId" = CASE
      WHEN COALESCE(ss."sourceCount", 0) = 1
        AND COALESCE(po."ownerCount", 0) = 1
        AND gr."modelCount" > 0
        AND gr."validCount" = gr."modelCount"
        AND gr."ratioCount" = 1
      THEN ss."upstreamGroupId"
      ELSE NULL
    END,
    "syncStatus" = 'idle',
    "syncError" = CASE
      WHEN COALESCE(gr."modelCount", 0) = 0 OR gr."validCount" <> gr."modelCount" OR gr."ratioCount" <> 1
        THEN '历史模型分组倍率缺失、无效或不一致，请确认倍率并重新选择唯一上游渠道与分组'
      WHEN COALESCE(ss."sourceCount", 0) > 1 OR COALESCE(po."ownerCount", 0) > 1
        THEN '存在多条或重复的历史渠道映射，请重新选择唯一上游渠道与分组'
      WHEN COALESCE(ss."sourceCount", 0) = 1
        THEN '等待同步渠道目录与分组访问密钥'
      ELSE '尚未绑定上游渠道与分组'
    END,
    "updatedAt" = now()
FROM "billingGroups" target
LEFT JOIN "groupRatioStats" gr ON gr."groupId" = target."id"
LEFT JOIN "sourceStats" ss ON ss."groupId" = target."id"
LEFT JOIN "pairOwnerStats" po ON po."sourceChannelId" = ss."sourceChannelId" AND po."upstreamGroupId" = ss."upstreamGroupId"
WHERE bg."id" = target."id"
  AND bg."sourceChannelId" IS NULL;

ALTER TABLE "modelPrices"
  ADD COLUMN IF NOT EXISTS "billingGroupReason" TEXT;

ALTER TABLE "pricingSyncState"
  ADD COLUMN IF NOT EXISTS "catalogSourceRevision" BIGINT;

-- 将旧含上游分组倍率的已同步价格置为 missing，等待按无组倍率的基础价格重新计算，保留 enabled 与历史价格快照。
UPDATE "modelPrices"
SET "pricingSyncStatus" = 'missing',
    "pricingSyncReason" = '升级为独立分组倍率计费，等待按基础价格重新同步',
    "billingGroupId" = NULL,
    "billingGroupReason" = '等待渠道目录与分组同步后重新归属',
    "updatedAt" = now()
WHERE "pricingSyncStatus" IN ('synced', 'stale');

UPDATE "pricingSyncState"
SET "syncStatus" = CASE WHEN "sourceChannelId" IS NOT NULL THEN 'idle' ELSE 'disabled' END,
    "catalogSourceRevision" = NULL,
    "lastError" = NULL,
    "leaseOwner" = NULL,
    "leaseExpiresAt" = NULL,
    "updatedAt" = now()
WHERE "id" = 1;

-- 授予 codaGateway 最小业务路由读取与 FOR SHARE 锁权限；严禁授予 channelCatalogs.catalog、channels.sealedAccessToken 与 ssoConfig。
GRANT SELECT (
  "id", "label", "ratio", "sourceChannelId", "upstreamGroupId",
  "sealedApiKey", "credentialRevision", "bindingRevision",
  "syncStatus", "syncError", "conflictModelIds", "createdAt", "updatedAt"
) ON "billingGroups" TO "codaGateway";
GRANT UPDATE ("updatedAt") ON "billingGroups" TO "codaGateway";

GRANT SELECT (
  "channelId", "sourceRevision", "syncStatus", "lastSuccessAt", "updatedAt"
) ON "channelCatalogs" TO "codaGateway";
GRANT UPDATE ("updatedAt") ON "channelCatalogs" TO "codaGateway";

GRANT SELECT ("billingGroupId", "billingGroupReason") ON "modelPrices" TO "codaGateway";

-- 授予 codaGateway 最小业务路由读取与 FOR SHARE 锁权限；严禁授予 channelCatalogs.catalog、channels.sealedAccessToken 与 ssoConfig。
-- 共享计费与网关仅按 sourceChannelId + catalogSourceRevision 与目录版本核对准入，不再读取全局 sourceRevision 与 syncStatus。
GRANT SELECT (
  "id", "sourceChannelId", "pointsPerUsd", "catalogSourceRevision",
  "lastSuccessAt", "updatedAt"
) ON "pricingSyncState" TO "codaGateway";
GRANT UPDATE ("updatedAt") ON "pricingSyncState" TO "codaGateway";

GRANT SELECT ("updatedAt") ON "channels" TO "codaGateway";
