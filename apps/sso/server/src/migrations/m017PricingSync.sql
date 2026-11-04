CREATE TABLE IF NOT EXISTS "pricingSyncState" (
  "id" INTEGER PRIMARY KEY CHECK ("id" = 1),
  "sourceChannelId" UUID REFERENCES "channels"("id") ON DELETE SET NULL,
  "pointsPerUsd" BIGINT NOT NULL DEFAULT 700 CHECK ("pointsPerUsd" > 0 AND "pointsPerUsd" <= 1000000000),
  "defaultGroup" TEXT,
  "modelGroupOverrides" JSONB NOT NULL DEFAULT '{}'::jsonb,
  "sourceRevision" BIGINT NOT NULL DEFAULT 1,
  "syncStatus" TEXT NOT NULL DEFAULT 'disabled' CHECK ("syncStatus" IN ('disabled', 'idle', 'syncing', 'succeeded', 'partial', 'failed', 'sourceInvalid')),
  "lastAttemptAt" TIMESTAMPTZ,
  "lastSuccessAt" TIMESTAMPTZ,
  "lastError" TEXT,
  "upstreamUserGroup" TEXT,
  "categories" JSONB NOT NULL DEFAULT '[]'::jsonb,
  "groups" JSONB NOT NULL DEFAULT '[]'::jsonb,
  "modelReports" JSONB NOT NULL DEFAULT '[]'::jsonb,
  "leaseOwner" TEXT,
  "leaseExpiresAt" TIMESTAMPTZ,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO "pricingSyncState" ("id")
VALUES (1)
ON CONFLICT ("id") DO NOTHING;

ALTER TABLE "modelPrices"
  ADD COLUMN IF NOT EXISTS "pricingSourceChannelId" UUID REFERENCES "channels"("id") ON DELETE SET NULL,
  ADD COLUMN IF NOT EXISTS "pricingPointsPerUsd" BIGINT CHECK ("pricingPointsPerUsd" IS NULL OR "pricingPointsPerUsd" > 0),
  ADD COLUMN IF NOT EXISTS "pricingCategory" TEXT,
  ADD COLUMN IF NOT EXISTS "pricingGroup" TEXT,
  ADD COLUMN IF NOT EXISTS "pricingGroupRatio" DOUBLE PRECISION,
  ADD COLUMN IF NOT EXISTS "pricingModelRatio" DOUBLE PRECISION,
  ADD COLUMN IF NOT EXISTS "pricingCompletionRatio" DOUBLE PRECISION,
  ADD COLUMN IF NOT EXISTS "pricingModelPrice" DOUBLE PRECISION,
  ADD COLUMN IF NOT EXISTS "pricingInputPer1kText" TEXT,
  ADD COLUMN IF NOT EXISTS "pricingOutputPer1kText" TEXT,
  ADD COLUMN IF NOT EXISTS "pricingPerCallText" TEXT,
  ADD COLUMN IF NOT EXISTS "pricingManualLocked" BOOLEAN NOT NULL DEFAULT false,
  ADD COLUMN IF NOT EXISTS "pricingSyncStatus" TEXT NOT NULL DEFAULT 'manual' CHECK ("pricingSyncStatus" IN ('manual', 'synced', 'stale', 'unsupported', 'missing')),
  ADD COLUMN IF NOT EXISTS "pricingSyncReason" TEXT,
  ADD COLUMN IF NOT EXISTS "pricingSyncedAt" TIMESTAMPTZ;
