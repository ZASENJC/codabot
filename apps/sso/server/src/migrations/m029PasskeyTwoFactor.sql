-- Coda 账号双重验证支持身份验证器（TOTP）与通行密钥（Passkey）二选一。
ALTER TABLE "users" ADD COLUMN IF NOT EXISTS "twoFactorMethod" TEXT CHECK("twoFactorMethod" IN ('totp', 'passkey'));
ALTER TABLE "users" ADD COLUMN IF NOT EXISTS "sealedPasskey" TEXT;
ALTER TABLE "users" ADD COLUMN IF NOT EXISTS "passkeySignCount" BIGINT;

UPDATE "users"
SET "twoFactorMethod" = 'totp',
    "sealedPasskey" = NULL,
    "passkeySignCount" = NULL
WHERE "totpEnabled" = true AND "sealedTotpSecret" IS NOT NULL;

UPDATE "users"
SET "totpEnabled" = false,
    "twoFactorMethod" = NULL,
    "sealedTotpSecret" = NULL,
    "lastTotpStep" = NULL,
    "sealedPasskey" = NULL,
    "passkeySignCount" = NULL
WHERE "totpEnabled" = false OR ("sealedTotpSecret" IS NULL AND "sealedPasskey" IS NULL);

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_constraint WHERE conname = 'usersTwoFactorExclusiveCheck'
  ) THEN
    ALTER TABLE "users" ADD CONSTRAINT "usersTwoFactorExclusiveCheck" CHECK (
      ("totpEnabled" = false AND "twoFactorMethod" IS NULL AND "sealedTotpSecret" IS NULL AND "sealedPasskey" IS NULL)
      OR ("totpEnabled" = true AND "twoFactorMethod" = 'totp' AND "sealedTotpSecret" IS NOT NULL AND "sealedPasskey" IS NULL)
      OR ("totpEnabled" = true AND "twoFactorMethod" = 'passkey' AND "sealedPasskey" IS NOT NULL AND "sealedTotpSecret" IS NULL)
    );
  END IF;
END
$$;
