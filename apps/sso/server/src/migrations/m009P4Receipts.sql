ALTER TABLE "usage" ADD COLUMN IF NOT EXISTS "requestHash" TEXT NOT NULL DEFAULT '';
ALTER TABLE "usage" ADD COLUMN IF NOT EXISTS "sealedReceipt" TEXT;
ALTER TABLE "usage" ADD COLUMN IF NOT EXISTS "nextCheckAt" TIMESTAMPTZ;
ALTER TABLE "usage" ADD COLUMN IF NOT EXISTS "reconcileReason" TEXT;

CREATE INDEX IF NOT EXISTS "usageReconcileDueIdx"
  ON "usage" ("nextCheckAt" ASC)
  WHERE "state" IN ('running', 'unknown') AND "sealedTask" IS NOT NULL AND "nextCheckAt" IS NOT NULL;
