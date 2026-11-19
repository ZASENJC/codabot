-- 站点上限观察记录（设计文档 §9.3、§10.1）：SSO 与网关读取站点实时权益时，记下站点登录态返回的 coda_usable_groups。
-- 只供后台「上游与分组」在站点公开 /api/pricing 不可用时展示站点上限，不作授权或计费输入。
-- "codaUsableGroups" 为 NULL 表示站点未配置上限；从未观察到的站点没有行，后台显示「未知」。
CREATE TABLE IF NOT EXISTS "siteUsableGroups" (
  "tenant" TEXT PRIMARY KEY CHECK ("tenant" IN ('siteA', 'siteB')),
  "codaUsableGroups" TEXT[] CHECK ("codaUsableGroups" IS NULL OR cardinality("codaUsableGroups") <= 1024),
  "observedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 网关只追加或刷新观察记录；ON CONFLICT DO UPDATE 要求对冲突键与被更新列有 SELECT 权限，因此一并授予只读。
GRANT SELECT ("tenant", "codaUsableGroups", "observedAt"),
      INSERT ("tenant", "codaUsableGroups", "observedAt"),
      UPDATE ("codaUsableGroups", "observedAt") ON "siteUsableGroups" TO "codaGateway";
