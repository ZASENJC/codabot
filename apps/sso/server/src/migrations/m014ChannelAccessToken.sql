ALTER TABLE "channels"
  ADD COLUMN IF NOT EXISTS "sealedAccessToken" TEXT;
