-- 钱包余额与积分批次一致性自愈（在 m013 版本基础上追加对账，保留 users 行锁顺序）。
-- 不变量：wallets.balance = SUM(未过期 pointLots.available) + SUM(state='held' holds.heldPoints)。
-- 任何绕过 ledger 直接改 wallets.balance 的写法（手工 SQL、补数、迁移疏漏）都会让“有余额无批次”的账号在首次预扣时
-- 报 insufficient_unexpired_point_lots 而 500。ssoExpireUserAvailablePoints 已在每条记账路径上运行并持有钱包行锁，
-- 是最合适的对账点：检测正向漂移（余额大于覆盖）时补一条 adjust 流水，由批次同步触发器自动生成对应批次；
-- 反向漂移（覆盖大于余额）属真实不一致，继续报 mismatch 让运维介入，不静默增发或销毁积分。
CREATE OR REPLACE FUNCTION "ssoExpireUserAvailablePoints"(p_userId UUID) RETURNS BIGINT LANGUAGE plpgsql AS $$
DECLARE
  vWalletBalance BIGINT;
  vLot RECORD;
  vExpiredSum BIGINT := 0;
  vNextBalance BIGINT;
  vUnexpiredLots BIGINT;
  vHeldPoints BIGINT;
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

  -- 自愈：余额超出未过期批次 + 进行中预扣覆盖的部分，补一条 adjust 流水生成批次。
  SELECT COALESCE(SUM("available"), 0) INTO vUnexpiredLots
    FROM "pointLots"
    WHERE "userId" = p_userId AND "available" > 0 AND ("expiresAt" IS NULL OR "expiresAt" > now());
  SELECT COALESCE(SUM("heldPoints"), 0) INTO vHeldPoints
    FROM "holds"
    WHERE "userId" = p_userId AND "state" = 'held';
  vUncovered := vWalletBalance - vUnexpiredLots - vHeldPoints;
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
