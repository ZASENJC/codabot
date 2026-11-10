-- 站点租户分组目录与可见性：SSO 与网关读取站点权益时记下用户可用的分组，管理员在后台选择对该租户全体用户隐藏哪些分组。
-- 隐藏只做收窄：被隐藏分组的模型条目不列出、网关不路由，不会放开站点本身未授予的分组。
CREATE TABLE IF NOT EXISTS "siteGroups" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('siteA', 'siteB')),
  "groupId" TEXT NOT NULL CHECK (length("groupId") BETWEEN 1 AND 256),
  "label" TEXT NOT NULL CHECK (length("label") BETWEEN 1 AND 512),
  "hidden" BOOLEAN NOT NULL DEFAULT false,
  "firstSeenAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "lastSeenAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "groupId")
);

-- 网关只读可见性、只追加或刷新分组目录（名称与最近出现时间），不能修改 hidden。
-- ON CONFLICT DO UPDATE 要求对被更新的列也有 SELECT 权限，因此 label 与 lastSeenAt 一并授予只读。
GRANT SELECT ("tenant", "groupId", "label", "hidden", "lastSeenAt") ON "siteGroups" TO "codaGateway";
GRANT INSERT ("tenant", "groupId", "label", "lastSeenAt"), UPDATE ("label", "lastSeenAt") ON "siteGroups" TO "codaGateway";
