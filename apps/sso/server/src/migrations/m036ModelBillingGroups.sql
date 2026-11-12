-- 分组定价管理改为多分组归属：同一模型可同时属于多个本地分组（各自绑定上游渠道与倍率），由用户在模型列表中按分组条目选择。
-- 归属关系由 SSO 按各分组的上游目录重算后写入本表；modelPrices."billingGroupId" 保留为主分组（最早创建、沿用原模型 ID 的条目）。
CREATE TABLE IF NOT EXISTS "modelBillingGroups" (
  "modelId" TEXT NOT NULL REFERENCES "modelPrices"("modelId") ON DELETE CASCADE,
  "billingGroupId" UUID NOT NULL REFERENCES "billingGroups"("id") ON DELETE CASCADE,
  PRIMARY KEY ("modelId", "billingGroupId")
);

CREATE INDEX IF NOT EXISTS "modelBillingGroupsGroupIdx" ON "modelBillingGroups" ("billingGroupId");

INSERT INTO "modelBillingGroups" ("modelId", "billingGroupId")
SELECT "modelId", "billingGroupId" FROM "modelPrices" WHERE "billingGroupId" IS NOT NULL
ON CONFLICT DO NOTHING;

-- 不再判定跨分组重叠冲突；旧冲突模型在下次重算时按主分组重新归属。列保留只为兼容旧授权，不再写入。
UPDATE "billingGroups" SET "conflictModelIds" = '[]'::jsonb WHERE "conflictModelIds" <> '[]'::jsonb;
UPDATE "modelPrices"
SET "billingGroupReason" = '等待渠道目录与分组同步后重新归属'
WHERE "billingGroupId" IS NULL AND "billingGroupReason" LIKE '分组冲突%';

GRANT SELECT ("modelId", "billingGroupId") ON "modelBillingGroups" TO "codaGateway";
