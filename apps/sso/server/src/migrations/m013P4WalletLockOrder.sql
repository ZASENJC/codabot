CREATE OR REPLACE FUNCTION "ssoExpireUserAvailablePoints"(p_userId UUID) RETURNS BIGINT LANGUAGE plpgsql AS $$
DECLARE
  vWalletBalance BIGINT;
  vLot RECORD;
  vExpiredSum BIGINT := 0;
  vNextBalance BIGINT;
BEGIN
  PERFORM "id" FROM "users" WHERE "id" = p_userId FOR UPDATE;
  IF NOT FOUND THEN RETURN 0; END IF;

  SELECT "balance" INTO vWalletBalance FROM "wallets" WHERE "userId" = p_userId FOR UPDATE;
  IF NOT FOUND THEN RETURN 0; END IF;

  FOR vLot IN
    SELECT "id", "available" FROM "pointLots"
    WHERE "userId" = p_userId AND "available" > 0 AND "expiresAt" IS NOT NULL AND "expiresAt" <= now()
    ORDER BY "expiresAt" ASC, "createdAt" ASC, "id" ASC
    FOR UPDATE
  LOOP
    IF vLot."available" > vWalletBalance - vExpiredSum THEN
      RAISE EXCEPTION 'point_lot_wallet_balance_mismatch';
    END IF;
    UPDATE "pointLots" SET "available" = 0, "updatedAt" = now() WHERE "id" = vLot."id";
    vExpiredSum := vExpiredSum + vLot."available";
  END LOOP;

  IF vExpiredSum > 0 THEN
    vNextBalance := vWalletBalance - vExpiredSum;
    UPDATE "wallets" SET "balance" = vNextBalance, "updatedAt" = now() WHERE "userId" = p_userId;
    INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
    VALUES (gen_random_uuid(), p_userId, 'expire', -vExpiredSum, vNextBalance, 'pointExpiry', gen_random_uuid()::text, '积分到期自动清理');
  END IF;

  RETURN vExpiredSum;
END;
$$;
