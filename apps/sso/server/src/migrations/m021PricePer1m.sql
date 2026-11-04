-- 模型单价统一按每百万 Token（1M）存储，并持久化 AITREEZ 实际结算用的计费表达式。
-- quota 列数值 × 1000：每千 Token quota → 每百万 Token quota；精确十进制文本同步 × 1000（积分，最多 6 位小数 × 1000 仍为有限小数）。
ALTER TABLE "modelPrices" RENAME COLUMN "inputPointsPer1k" TO "inputPointsPer1m";
ALTER TABLE "modelPrices" RENAME COLUMN "outputPointsPer1k" TO "outputPointsPer1m";
ALTER TABLE "modelPrices" RENAME COLUMN "pricingInputPer1kText" TO "pricingInputPer1mText";
ALTER TABLE "modelPrices" RENAME COLUMN "pricingOutputPer1kText" TO "pricingOutputPer1mText";
UPDATE "modelPrices"
SET "inputPointsPer1m" = "inputPointsPer1m" * 1000,
    "outputPointsPer1m" = "outputPointsPer1m" * 1000,
    "pricingInputPer1mText" = trim_scale("pricingInputPer1mText"::numeric * 1000)::text,
    "pricingOutputPer1mText" = trim_scale("pricingOutputPer1mText"::numeric * 1000)::text;
ALTER TABLE "modelPrices"
  ADD COLUMN IF NOT EXISTS "pricingBillingExpr" TEXT;
-- 旧同步只记录基础倍率，不含缓存、分档与时段规则：全部等待按上游真实计费重新同步后才可调用。
UPDATE "modelPrices"
SET "pricingSyncStatus" = 'missing',
    "pricingSyncReason" = '价格已改为每百万 Token 并按上游计费表达式结算，等待重新同步',
    "updatedAt" = now()
WHERE "pricingSyncStatus" IN ('synced', 'stale');
UPDATE "pricingSyncState"
SET "sourceRevision" = "sourceRevision" + 1,
    "syncStatus" = CASE WHEN "sourceChannelId" IS NULL THEN 'disabled' ELSE 'idle' END,
    "updatedAt" = now()
WHERE "id" = 1;
