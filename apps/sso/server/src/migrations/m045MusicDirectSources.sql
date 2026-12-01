-- 音乐直连来源元数据表（设计见 docs/musicDirectSourceDesign.md）：
-- 独立于伙伴音乐通道，仅由模型网关 /v1/music/sources* 与 /v1/music/tasks 读写，保存用户音频的幂等、配额、留存与租约状态。
-- 严禁写入预签名 URL、桶名或存储凭据。
CREATE TABLE IF NOT EXISTS "musicDirectSources" (
  "id" TEXT PRIMARY KEY CHECK ("id" ~ '^msrc_[0-9a-f]{32}$'),
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('coda', 'siteA', 'siteB')),
  "requestId" TEXT NOT NULL CHECK (char_length("requestId") BETWEEN 1 AND 128),
  "sha256" TEXT NOT NULL CHECK ("sha256" ~ '^[0-9a-f]{64}$'),
  "objectKey" TEXT NOT NULL UNIQUE CHECK (char_length("objectKey") BETWEEN 1 AND 512),
  "mimeType" TEXT NOT NULL CHECK (char_length("mimeType") BETWEEN 1 AND 128),
  "bytes" BIGINT NOT NULL CHECK ("bytes" > 0 AND "bytes" <= 20971520),
  "durationMs" INTEGER CHECK ("durationMs" IS NULL OR ("durationMs" > 0 AND "durationMs" <= 600000)),
  "state" TEXT NOT NULL CHECK ("state" IN ('uploading', 'ready', 'failed', 'deleted', 'expired')),
  "errorCode" TEXT CHECK ("errorCode" IS NULL OR char_length("errorCode") <= 64),
  "leaseUntil" TIMESTAMPTZ,
  "expiresAt" TIMESTAMPTZ NOT NULL,
  "cleanedAt" TIMESTAMPTZ,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE ("userId", "requestId")
);

CREATE INDEX IF NOT EXISTS "musicDirectSourcesUserCreatedIdx"
  ON "musicDirectSources" ("userId", "createdAt" DESC);

CREATE INDEX IF NOT EXISTS "musicDirectSourcesActiveBytesIdx"
  ON "musicDirectSources" ("userId")
  WHERE "cleanedAt" IS NULL AND "state" IN ('uploading', 'ready', 'deleted', 'expired');

CREATE INDEX IF NOT EXISTS "musicDirectSourcesCleanupIdx"
  ON "musicDirectSources" ("state", "expiresAt", "leaseUntil")
  WHERE "cleanedAt" IS NULL;

-- 仅向网关最小权限角色授予所需列的 SELECT / INSERT / UPDATE（不授予 DELETE，保留墓碑用于 24 小时滚动配额与审计）。
GRANT SELECT (
  "id", "userId", "tenant", "requestId", "sha256", "objectKey", "mimeType",
  "bytes", "durationMs", "state", "errorCode", "leaseUntil", "expiresAt",
  "cleanedAt", "createdAt", "updatedAt"
),
INSERT (
  "id", "userId", "tenant", "requestId", "sha256", "objectKey", "mimeType",
  "bytes", "durationMs", "state", "errorCode", "leaseUntil", "expiresAt",
  "cleanedAt", "createdAt", "updatedAt"
),
UPDATE (
  "durationMs", "state", "errorCode", "leaseUntil", "expiresAt", "cleanedAt", "updatedAt"
) ON "musicDirectSources" TO "codaGateway";
