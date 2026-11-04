ALTER TABLE "pricingSyncState"
  ADD COLUMN IF NOT EXISTS "categoryGroups" JSONB NOT NULL DEFAULT '{}'::jsonb,
  ADD COLUMN IF NOT EXISTS "categoryGroupReports" JSONB NOT NULL DEFAULT '[]'::jsonb;
