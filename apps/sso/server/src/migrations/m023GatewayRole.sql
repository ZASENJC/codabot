-- 模型网关专用数据库角色：只授予网关实际执行的 SQL 所需的表与列，签名私钥、密码哈希、TOTP、恢复码、
-- 客户端密钥哈希、渠道 accessToken 与管理、支付、邮件等 SSO 数据一律不可读写。网关启动时校验连接角色，越权即拒绝启动。
-- 角色默认 NOLOGIN，部署时由运维为其设置登录口令（见 docs/cloudSso.md）。之后的迁移若让网关读写新的表或列，须在同一迁移中补充授权。
-- 行锁（FOR UPDATE / FOR SHARE）要求对该表至少一列有 UPDATE 权限：users、oidcAuthCodes、modelPrices、channels 只授予无业务含义的时间列。
DO $$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE "rolname" = 'codaGateway') THEN
    CREATE ROLE "codaGateway" NOLOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS;
  END IF;
END
$$;

DO $$
BEGIN
  EXECUTE format('GRANT CONNECT ON DATABASE %I TO "codaGateway"', current_database());
END
$$;
GRANT USAGE ON SCHEMA public TO "codaGateway";

-- 启动时解封存储密钥；只读。
GRANT SELECT ON "storageKey" TO "codaGateway";
-- 只读取公钥，不能读取 sealedPrivateJwk。
GRANT SELECT ("publicJwk", "expiresAt", "createdAt") ON "signingKeys" TO "codaGateway";
GRANT SELECT ("clientId", "name", "clientType", "redirectUris", "postLogoutRedirectUris", "allowedTenants", "allowedScopes",
  "defaultAudience", "allowedAudiences", "requireConsent", "enabled") ON "oidcClients" TO "codaGateway";

GRANT SELECT ("id", "tenant", "username", "displayName", "status", "authVersion") ON "users" TO "codaGateway";
GRANT UPDATE ("updatedAt") ON "users" TO "codaGateway";
GRANT SELECT ("id", "userId", "tenant", "sealed", "revoked", "expiresAt") ON "sessions" TO "codaGateway";
GRANT UPDATE ("sealed", "revoked") ON "sessions" TO "codaGateway";
GRANT SELECT ("codeHash", "sessionId") ON "oidcAuthCodes" TO "codaGateway";
GRANT UPDATE ("createdAt") ON "oidcAuthCodes" TO "codaGateway";
GRANT SELECT ("tokenHash", "familyId", "clientId", "userId", "sessionId", "tenant", "state", "invalidated", "idleExpiresAt", "absoluteExpiresAt")
  ON "oidcRefreshTokens" TO "codaGateway";
GRANT UPDATE ("state") ON "oidcRefreshTokens" TO "codaGateway";
-- 撤销会话时由触发器写入。
GRANT SELECT ("id"), INSERT ("id") ON "musicPartnerClosedSessions" TO "codaGateway";

GRANT SELECT ("userId", "balance") ON "wallets" TO "codaGateway";
GRANT INSERT ("userId", "balance"), UPDATE ("balance", "updatedAt") ON "wallets" TO "codaGateway";
GRANT SELECT ("id", "userId", "requestId", "modelId", "heldPoints", "settledPoints", "state", "priceSnapshot") ON "holds" TO "codaGateway";
GRANT INSERT ("id", "userId", "requestId", "modelId", "heldPoints", "state", "priceSnapshot"),
  UPDATE ("state", "settledPoints", "updatedAt") ON "holds" TO "codaGateway";
-- 账本只追加，网关不读取历史账本。
GRANT INSERT ("id", "userId", "type", "delta", "balanceAfter", "referenceType", "referenceId", "note") ON "ledger" TO "codaGateway";
GRANT SELECT ("id", "userId", "available", "expiresAt", "createdAt") ON "pointLots" TO "codaGateway";
GRANT UPDATE ("available", "updatedAt") ON "pointLots" TO "codaGateway";
GRANT SELECT, INSERT, DELETE, UPDATE ("points") ON "pointHoldLots" TO "codaGateway";
-- 不允许改写记录的用户、租户与请求标识。
GRANT SELECT ON "usage" TO "codaGateway";
GRANT INSERT ("id", "userId", "tenant", "requestId", "requestHash", "modelId", "mediaType", "state"),
  UPDATE ("state", "channelId", "inputTokens", "outputTokens", "cachedTokens", "cacheCreationTokens", "pointsCharged",
    "platformSubsidyPoints", "sealedTask", "sealedReceipt", "reconcileReason", "nextCheckAt", "updatedAt") ON "usage" TO "codaGateway";

GRANT SELECT ON "modelPrices" TO "codaGateway";
GRANT UPDATE ("updatedAt") ON "modelPrices" TO "codaGateway";
GRANT SELECT ("id", "sourceChannelId") ON "pricingSyncState" TO "codaGateway";
-- 不能读取 sealedAccessToken。
GRANT SELECT ("id", "name", "baseUrl", "sealedApiKey", "models", "weight", "priority", "downloadOrigins", "enabled", "createdAt")
  ON "channels" TO "codaGateway";
GRANT UPDATE ("updatedAt") ON "channels" TO "codaGateway";

GRANT EXECUTE ON FUNCTION "ssoExpireUserAvailablePoints"(UUID) TO "codaGateway";
