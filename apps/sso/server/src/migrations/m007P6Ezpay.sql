ALTER TABLE "orders" ADD COLUMN "requestId" UUID;
ALTER TABLE "orders" ADD COLUMN "gatewayOrigin" TEXT;
ALTER TABLE "orders" ADD COLUMN "pid" TEXT;
ALTER TABLE "orders" ADD COLUMN "sealedMerchant" TEXT;
ALTER TABLE "orders" ADD COLUMN "checkoutUrl" TEXT;

ALTER TABLE "rechargePackages" ADD CONSTRAINT "rechargePackagesAmountCentsMax" CHECK ("amountCents" > 0 AND "amountCents" <= 99999999999999);
ALTER TABLE "rechargePackages" ADD CONSTRAINT "rechargePackagesTotalPointsBounds" CHECK ("points" > 0 AND "bonusPoints" >= 0 AND ("points"::numeric + "bonusPoints"::numeric) <= 9223372036854775807);
ALTER TABLE "orders" ADD CONSTRAINT "ordersAmountCentsMax" CHECK ("amountCents" > 0 AND "amountCents" <= 99999999999999);

CREATE UNIQUE INDEX "ordersUserRequestId" ON "orders" ("userId", "requestId") WHERE "requestId" IS NOT NULL;
CREATE INDEX "ordersPendingCreatedAt" ON "orders" ("state", "createdAt") WHERE "state" = 'pending';
CREATE INDEX "ordersPendingUpdatedAt" ON "orders" ("state", "updatedAt", "id") WHERE "state" = 'pending';
