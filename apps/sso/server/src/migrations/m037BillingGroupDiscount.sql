-- 分组倍率折扣：基点（10000 = 原价，8000 = 八折）。Coda 实付倍率 = ratio × discountBps ÷ 10000，展示与预扣同一算法，已有分组默认不打折。
ALTER TABLE "billingGroups"
  ADD COLUMN IF NOT EXISTS "discountBps" INTEGER NOT NULL DEFAULT 10000
  CONSTRAINT "billingGroupsDiscountBpsCheck" CHECK ("discountBps" > 0 AND "discountBps" <= 10000);

-- 网关预扣按所选分组读取折扣，与 ratio 同为只读列授权。
GRANT SELECT ("discountBps") ON "billingGroups" TO "codaGateway";
