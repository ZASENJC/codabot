-- DeepSeek 限时活动下线：删除活动配置、站点账号到 Coda 的返利关联、返利入账记录，以及只为返利扫描建的用量索引。
-- 已发放的活动赠分保留在 ledger（referenceType = 'siteRebate'）、pointLots 与钱包余额中，不回收；网关对活动配置的列授权随表一并删除。
DROP INDEX IF EXISTS "usageSiteSucceededTextCreatedIdx";
DROP TABLE IF EXISTS "siteRebates";
DROP TABLE IF EXISTS "siteCodaLinks";
DROP TABLE IF EXISTS "deepseekPromoConfig";
