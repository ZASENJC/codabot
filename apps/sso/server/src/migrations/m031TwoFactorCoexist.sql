-- 身份验证器（TOTP）与通行密钥（Passkey）可同时启用，登录时任选一种；各方式以自身凭据是否存在判定。
-- "totpEnabled" 沿用为「已启用任一双重验证」，管理员权限等判断不变；恢复码在全部方式删除后清空。
ALTER TABLE "users" DROP CONSTRAINT IF EXISTS "usersTwoFactorExclusiveCheck";
ALTER TABLE "users" DROP COLUMN IF EXISTS "twoFactorMethod";

UPDATE "users"
SET "totpEnabled" = ("sealedTotpSecret" IS NOT NULL OR "sealedPasskey" IS NOT NULL),
    "lastTotpStep" = CASE WHEN "sealedTotpSecret" IS NULL THEN NULL ELSE "lastTotpStep" END,
    "passkeySignCount" = CASE WHEN "sealedPasskey" IS NULL THEN NULL ELSE "passkeySignCount" END,
    "recoveryCodeHashes" = CASE
      WHEN "sealedTotpSecret" IS NULL AND "sealedPasskey" IS NULL THEN '[]'::jsonb
      ELSE "recoveryCodeHashes"
    END;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1 FROM pg_constraint WHERE conname = 'usersTwoFactorStateCheck'
  ) THEN
    ALTER TABLE "users" ADD CONSTRAINT "usersTwoFactorStateCheck" CHECK (
      "totpEnabled" = ("sealedTotpSecret" IS NOT NULL OR "sealedPasskey" IS NOT NULL)
    );
  END IF;
END
$$;
