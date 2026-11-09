CREATE TABLE IF NOT EXISTS "billingGroups" (
  "id" UUID PRIMARY KEY,
  "label" TEXT NOT NULL CHECK (length("label") BETWEEN 1 AND 64),
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "billingGroupSources" (
  "groupId" UUID NOT NULL REFERENCES "billingGroups"("id") ON DELETE CASCADE,
  "sourceChannelId" UUID NOT NULL REFERENCES "channels"("id") ON DELETE CASCADE,
  "upstreamGroupId" TEXT NOT NULL CHECK (length("upstreamGroupId") BETWEEN 1 AND 128),
  PRIMARY KEY ("groupId", "sourceChannelId", "upstreamGroupId")
);

CREATE INDEX IF NOT EXISTS "billingGroupSourcesSourceIdx"
  ON "billingGroupSources" ("sourceChannelId", "upstreamGroupId");

ALTER TABLE "pricingSyncState"
  ADD COLUMN IF NOT EXISTS "categoryGroupIds" JSONB NOT NULL DEFAULT '{}'::jsonb;

ALTER TABLE "modelPrices"
  ADD COLUMN IF NOT EXISTS "billingGroupId" UUID REFERENCES "billingGroups"("id") ON DELETE SET NULL;
