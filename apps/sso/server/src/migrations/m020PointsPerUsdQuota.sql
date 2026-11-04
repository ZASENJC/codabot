-- 1 积分 = 1 美元 = 1 人民币 = 500000 quota：账本类 BIGINT 列统一存 quota，对外展示为积分；上游换算比例默认 1，非 1 的旧比例改为 1 并触发全量重新同步。
ALTER TABLE "pricingSyncState"
  ALTER COLUMN "pointsPerUsd" SET DEFAULT 1;
UPDATE "modelPrices"
SET "pricingSyncStatus" = 'missing',
    "pricingSyncReason" = '积分换算比例已改为 1 积分 = 1 美元，等待重新同步',
    "updatedAt" = now()
WHERE "pricingSyncStatus" IN ('synced', 'stale')
  AND EXISTS (SELECT 1 FROM "pricingSyncState" WHERE "id" = 1 AND "pointsPerUsd" <> 1);
UPDATE "pricingSyncState"
SET "pointsPerUsd" = 1,
    "sourceRevision" = "sourceRevision" + 1,
    "syncStatus" = CASE WHEN "sourceChannelId" IS NULL THEN 'disabled' ELSE 'idle' END,
    "updatedAt" = now()
WHERE "id" = 1 AND "pointsPerUsd" <> 1;

-- 存量账本数据按用户从积分换算为 quota：钱包余额 < 100000000 视为尚未转换（该用户的钱包、批次、预扣、流水与用量一并 × 500000）。
-- ledger 为只追加表，仅在本迁移内临时停用其更新拦截触发器；AFTER INSERT 的批次同步触发器不会被 UPDATE 触发。
CREATE TEMP TABLE "quotaMigrationUsers" ON COMMIT DROP AS
  SELECT "userId" FROM "wallets" WHERE "balance" < 100000000;

ALTER TABLE "ledger" DISABLE TRIGGER "ledgerRejectUpdateDelete";
UPDATE "ledger"
SET "delta" = "delta" * 500000,
    "balanceAfter" = "balanceAfter" * 500000
WHERE "userId" IN (SELECT "userId" FROM "quotaMigrationUsers");
ALTER TABLE "ledger" ENABLE TRIGGER "ledgerRejectUpdateDelete";

UPDATE "pointHoldLots"
SET "points" = "points" * 500000
WHERE "lotId" IN (SELECT "id" FROM "pointLots" WHERE "userId" IN (SELECT "userId" FROM "quotaMigrationUsers"));
UPDATE "pointLots"
SET "available" = "available" * 500000
WHERE "userId" IN (SELECT "userId" FROM "quotaMigrationUsers");
UPDATE "holds"
SET "heldPoints" = "heldPoints" * 500000,
    "settledPoints" = "settledPoints" * 500000
WHERE "userId" IN (SELECT "userId" FROM "quotaMigrationUsers");
UPDATE "usage"
SET "pointsCharged" = "pointsCharged" * 500000,
    "platformSubsidyPoints" = "platformSubsidyPoints" * 500000
WHERE "userId" IN (SELECT "userId" FROM "quotaMigrationUsers");
UPDATE "wallets"
SET "balance" = "balance" * 500000
WHERE "userId" IN (SELECT "userId" FROM "quotaMigrationUsers");
