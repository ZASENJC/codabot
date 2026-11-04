ALTER TABLE "orders" ADD COLUMN IF NOT EXISTS "expiryDays" INTEGER CHECK ("expiryDays" IS NULL OR ("expiryDays" >= 1 AND "expiryDays" <= 3650));

CREATE TABLE IF NOT EXISTS "pointLots" (
  "id" UUID PRIMARY KEY,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "sourceLedgerId" UUID UNIQUE REFERENCES "ledger"("id") ON DELETE SET NULL,
  "available" BIGINT NOT NULL CHECK("available" >= 0),
  "expiresAt" TIMESTAMPTZ,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS "pointLotsUserFifoIdx" ON "pointLots" ("userId", "expiresAt" ASC NULLS LAST, "createdAt" ASC, "id" ASC) WHERE "available" > 0;
CREATE INDEX IF NOT EXISTS "pointLotsExpiresIdx" ON "pointLots" ("expiresAt" ASC) WHERE "available" > 0 AND "expiresAt" IS NOT NULL;

CREATE TABLE IF NOT EXISTS "pointHoldLots" (
  "holdId" UUID NOT NULL REFERENCES "holds"("id") ON DELETE CASCADE,
  "lotId" UUID NOT NULL REFERENCES "pointLots"("id") ON DELETE CASCADE,
  "points" BIGINT NOT NULL CHECK("points" >= 0),
  PRIMARY KEY("holdId", "lotId")
);

DO $$
DECLARE
  w RECORD;
  h RECORD;
  v_lotId UUID;
BEGIN
  FOR w IN
    SELECT "userId", "balance" FROM "wallets" WHERE "balance" > 0
      AND NOT EXISTS (SELECT 1 FROM "pointLots" pl WHERE pl."userId" = "wallets"."userId")
  LOOP
    INSERT INTO "pointLots" ("id", "userId", "sourceLedgerId", "available", "expiresAt", "createdAt", "updatedAt")
    VALUES (gen_random_uuid(), w."userId", NULL, w."balance", NULL, now(), now());
  END LOOP;

  FOR h IN
    SELECT "id", "userId", "heldPoints", "createdAt" FROM "holds" WHERE "state" = 'held' AND "heldPoints" > 0
      AND NOT EXISTS (SELECT 1 FROM "pointHoldLots" phl WHERE phl."holdId" = "holds"."id")
  LOOP
    v_lotId := gen_random_uuid();
    INSERT INTO "pointLots" ("id", "userId", "sourceLedgerId", "available", "expiresAt", "createdAt", "updatedAt")
    VALUES (v_lotId, h."userId", NULL, 0, NULL, h."createdAt", now());
    INSERT INTO "pointHoldLots" ("holdId", "lotId", "points")
    VALUES (h."id", v_lotId, h."heldPoints");
  END LOOP;
END;
$$;

CREATE OR REPLACE FUNCTION "ssoExpireUserAvailablePoints"(p_userId UUID) RETURNS BIGINT LANGUAGE plpgsql AS $$
DECLARE
  v_walletBalance BIGINT;
  v_lot RECORD;
  v_expiredSum BIGINT := 0;
  v_take BIGINT;
  v_nextBalance BIGINT;
BEGIN
  SELECT "balance" INTO v_walletBalance FROM "wallets" WHERE "userId" = p_userId FOR UPDATE;
  IF NOT FOUND THEN RETURN 0; END IF;

  FOR v_lot IN
    SELECT "id", "available" FROM "pointLots"
    WHERE "userId" = p_userId AND "available" > 0 AND "expiresAt" IS NOT NULL AND "expiresAt" <= now()
    ORDER BY "expiresAt" ASC, "createdAt" ASC, "id" ASC
    FOR UPDATE
  LOOP
    IF v_lot."available" > v_walletBalance - v_expiredSum THEN
      RAISE EXCEPTION 'point_lot_wallet_balance_mismatch';
    END IF;
    UPDATE "pointLots" SET "available" = 0, "updatedAt" = now() WHERE "id" = v_lot."id";
    v_expiredSum := v_expiredSum + v_lot."available";
  END LOOP;

  IF v_expiredSum > 0 THEN
    v_nextBalance := v_walletBalance - v_expiredSum;
    UPDATE "wallets" SET "balance" = v_nextBalance, "updatedAt" = now() WHERE "userId" = p_userId;
    INSERT INTO "ledger" ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note")
    VALUES (gen_random_uuid(), p_userId, 'expire', -v_expiredSum, v_nextBalance, 'pointExpiry', gen_random_uuid()::text, '积分到期自动清理');
  END IF;

  RETURN v_expiredSum;
END;
$$;

CREATE OR REPLACE FUNCTION "ssoSyncPointLotsFromLedger"() RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE
  v_expiryDaysText TEXT;
  v_expiryDays INTEGER;
  v_expiresAt TIMESTAMPTZ;
  v_remaining BIGINT;
  v_take BIGINT;
  v_holdId UUID;
  v_totalHeld BIGINT;
  v_charged BIGINT;
  v_lot RECORD;
  v_alloc RECORD;
BEGIN
  IF NEW."type" = 'expire' THEN
    IF NEW."delta" >= 0 THEN
      RAISE EXCEPTION 'invalid_expire_ledger_delta';
    END IF;
    RETURN NEW;
  END IF;

  IF NEW."type" IN ('gift', 'recharge') AND NEW."delta" <= 0 THEN
    RAISE EXCEPTION 'invalid_positive_credit_ledger_delta';
  END IF;

  IF NEW."type" = 'adjust' AND NEW."delta" = 0 THEN
    RAISE EXCEPTION 'invalid_adjust_ledger_delta';
  END IF;

  IF NEW."type" = 'hold' AND NEW."delta" >= 0 THEN
    RAISE EXCEPTION 'invalid_hold_ledger_delta';
  END IF;

  IF NEW."type" IN ('gift', 'recharge') OR (NEW."type" = 'adjust' AND NEW."delta" > 0) THEN
    IF NEW."delta" > 0 THEN
      IF NEW."type" = 'recharge' AND NEW."referenceType" = 'order' THEN
        SELECT "expiryDays" INTO v_expiryDays FROM "orders" WHERE "id" = NEW."referenceId";
        IF NOT FOUND THEN
          SELECT "value"->>'expiryDays' INTO v_expiryDaysText FROM "ssoConfig" WHERE "key" = 'points';
          IF v_expiryDaysText IS NOT NULL AND v_expiryDaysText ~ '^[0-9]+$' THEN
            v_expiryDays := v_expiryDaysText::integer;
          END IF;
        END IF;
      ELSE
        SELECT "value"->>'expiryDays' INTO v_expiryDaysText FROM "ssoConfig" WHERE "key" = 'points';
        IF v_expiryDaysText IS NOT NULL AND v_expiryDaysText ~ '^[0-9]+$' THEN
          v_expiryDays := v_expiryDaysText::integer;
        END IF;
      END IF;
      IF v_expiryDays IS NOT NULL AND v_expiryDays >= 1 AND v_expiryDays <= 3650 THEN
        v_expiresAt := COALESCE(NEW."createdAt", now()) + make_interval(days => v_expiryDays);
      END IF;
      INSERT INTO "pointLots" ("id", "userId", "sourceLedgerId", "available", "expiresAt", "createdAt", "updatedAt")
      VALUES (gen_random_uuid(), NEW."userId", NEW."id", NEW."delta", v_expiresAt, COALESCE(NEW."createdAt", now()), now());
    END IF;
    RETURN NEW;
  END IF;

  IF NEW."type" = 'hold' OR (NEW."type" = 'adjust' AND NEW."delta" < 0) THEN
    v_remaining := -NEW."delta";
    IF v_remaining <= 0 THEN
      RETURN NEW;
    END IF;
    IF NEW."type" = 'hold' THEN
      v_holdId := NEW."referenceId"::uuid;
    END IF;
    FOR v_lot IN
      SELECT "id", "available" FROM "pointLots"
      WHERE "userId" = NEW."userId" AND "available" > 0 AND ("expiresAt" IS NULL OR "expiresAt" > now())
      ORDER BY "expiresAt" ASC NULLS LAST, "createdAt" ASC, "id" ASC
      FOR UPDATE
    LOOP
      EXIT WHEN v_remaining <= 0;
      v_take := LEAST(v_lot."available", v_remaining);
      UPDATE "pointLots" SET "available" = "available" - v_take, "updatedAt" = now() WHERE "id" = v_lot."id";
      IF NEW."type" = 'hold' THEN
        INSERT INTO "pointHoldLots" ("holdId", "lotId", "points")
        VALUES (v_holdId, v_lot."id", v_take)
        ON CONFLICT ("holdId", "lotId") DO UPDATE SET "points" = "pointHoldLots"."points" + EXCLUDED."points";
      END IF;
      v_remaining := v_remaining - v_take;
    END LOOP;
    IF v_remaining > 0 THEN
      RAISE EXCEPTION 'insufficient_unexpired_point_lots';
    END IF;
    RETURN NEW;
  END IF;

  IF NEW."type" IN ('release', 'settle') THEN
    v_holdId := NEW."referenceId"::uuid;
    SELECT COALESCE(SUM("points"), 0) INTO v_totalHeld FROM "pointHoldLots" WHERE "holdId" = v_holdId;
    IF v_totalHeld = 0 AND NEW."delta" = 0 THEN RETURN NEW; END IF;
    IF NEW."type" = 'release' AND NEW."delta" <> v_totalHeld THEN
      RAISE EXCEPTION 'invalid_hold_release_delta';
    END IF;
    IF NEW."delta" < 0 OR NEW."delta" > v_totalHeld THEN
      RAISE EXCEPTION 'invalid_hold_settlement_delta';
    END IF;
    v_charged := CASE WHEN NEW."type" = 'release' THEN 0 ELSE v_totalHeld - NEW."delta" END;
    FOR v_alloc IN
      SELECT phl."lotId", phl."points"
      FROM "pointHoldLots" phl
      JOIN "pointLots" pl ON pl."id" = phl."lotId"
      WHERE phl."holdId" = v_holdId
      ORDER BY pl."expiresAt" ASC NULLS LAST, pl."createdAt" ASC, pl."id" ASC
      FOR UPDATE OF pl, phl
    LOOP
      v_take := LEAST(v_alloc."points", v_charged);
      v_charged := v_charged - v_take;
      IF v_alloc."points" - v_take > 0 THEN
        UPDATE "pointLots" SET "available" = "available" + (v_alloc."points" - v_take), "updatedAt" = now()
        WHERE "id" = v_alloc."lotId";
      END IF;
      DELETE FROM "pointHoldLots" WHERE "holdId" = v_holdId AND "lotId" = v_alloc."lotId";
    END LOOP;
    RETURN NEW;
  END IF;

  RETURN NEW;
END;
$$;

CREATE TRIGGER "ledgerPointLotsTrigger"
AFTER INSERT ON "ledger"
FOR EACH ROW EXECUTE FUNCTION "ssoSyncPointLotsFromLedger"();
