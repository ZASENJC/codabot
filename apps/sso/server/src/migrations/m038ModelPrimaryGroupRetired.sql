-- 管理员删除分组时外键把 modelPrices."billingGroupId" 置空，无法再区分“从未指定主分组”与“主分组已删除”。
-- 本列持久记录后者：为 true 时归属重算不再补主分组，裸模型 ID 保持失效，用户须改选该模型的其他分组条目。
-- 只由 SSO 删除分组与重算读写，网关不读取，不授予 codaGateway。
ALTER TABLE "modelPrices"
  ADD COLUMN IF NOT EXISTS "primaryGroupRetired" BOOLEAN NOT NULL DEFAULT false;
