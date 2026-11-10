-- 站点分组上游文本为分组介绍而非分组名称，不再读取与存储，统一按 groupId 标识。
ALTER TABLE "siteGroups" DROP COLUMN IF EXISTS "label";
