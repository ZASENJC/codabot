-- 修正 m026 的钱包与批次对账公式，保留原迁移历史，不在迁移中改写用户账务数据。
-- 预扣已同时减少 wallets.balance 与 pointLots.available，因此不变量是：
-- wallets.balance = SUM(未过期 pointLots.available)，进行中预扣不能再从余额中重复扣除。
-- 进行中 holds.heldPoints 与 pointHoldLots.points 独立核对；不一致时拒绝继续记账，由运维核查。
CREATE OR REPLACE FUNCTION "ssoExpireUserAvailablePoints"(p_userId UUID) RETURNS BIGINT LANGUAGE plpgsql AS $$
DECLARE
  vWalletBalance BIGINT;
  vLot RECORD;
  vExpiredSum BIGINT := 0;
  vNextBalance BIGINT;
  vUnexpiredLots BIGINT;
  vHeldPoints BIGINT;
  vHeldLotPoints BIGINT;
  vUncovered BIGINT;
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
    vWalletBalance := vNextBalance;
  END IF;

  SELECT COALESCE(SUM("heldPoints"), 0) INTO vHeldPoints
    FROM "holds"
    WHERE "userId" = p_userId AND "state" = 'held';
  SELECT COALESCE(SUM(phl."points"), 0) INTO vHeldLotPoints
    FROM "pointHoldLots" phl
    JOIN "holds" h ON h."id" = phl."holdId"
    WHERE h."userId" = p_userId AND h."state" = 'held';
  IF vHeldPoints <> vHeldLotPoints THEN
    RAISE EXCEPTION 'point_hold_lot_balance_mismatch';
  END IF;

  -- 自愈：余额超出未过期批次覆盖的部分，补一条 adjust 流水生成批次；预扣总额不参与该公式。
  SELECT COALESCE(SUM("available"), 0) INTO vUnexpiredLots
    FROM "pointLots"
    WHERE "userId" = p_userId AND "available" > 0 AND ("expiresAt" IS NULL OR "expiresAt" > now());
  vUncovered := vWalletBalance - vUnexpiredLots;
  IF vUncovered < 0 THEN
    RAISE EXCEPTION 'point_lot_wallet_balance_mismatch';
  END IF;
  IF vUncovered > 0 THEN
    INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
    VALUES (gen_random_uuid(), p_userId, 'adjust', vUncovered, vWalletBalance, 'reconcile', gen_random_uuid()::text, '积分批次与余额不一致自动补齐');
  END IF;

  RETURN vExpiredSum;
END;
$$;
