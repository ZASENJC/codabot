CREATE TABLE IF NOT EXISTS "storageKey" (
  "id" INTEGER PRIMARY KEY CHECK("id" = 1),
  "sealed" TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS "signingKeys" (
  "kid" TEXT PRIMARY KEY,
  "publicJwk" JSONB NOT NULL,
  "sealedPrivateJwk" TEXT NOT NULL,
  "active" BOOLEAN NOT NULL DEFAULT true,
  "notBefore" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "expiresAt" TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS "ssoConfig" (
  "key" TEXT PRIMARY KEY,
  "value" JSONB NOT NULL,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "users" (
  "id" UUID PRIMARY KEY,
  "tenant" TEXT NOT NULL CHECK("tenant" IN ('coda', 'siteA', 'siteB')),
  "subject" TEXT NOT NULL,
  "email" TEXT,
  "emailVerified" BOOLEAN NOT NULL DEFAULT false,
  "username" TEXT NOT NULL,
  "displayName" TEXT NOT NULL,
  "passwordHash" TEXT,
  "sealedTotpSecret" TEXT,
  "totpEnabled" BOOLEAN NOT NULL DEFAULT false,
  "lastTotpStep" BIGINT,
  "recoveryCodeHashes" JSONB NOT NULL DEFAULT '[]'::jsonb,
  "role" TEXT NOT NULL DEFAULT 'user' CHECK("role" IN ('user', 'admin')),
  "status" TEXT NOT NULL DEFAULT 'active' CHECK("status" IN ('active', 'disabled')),
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE("tenant", "subject")
);

CREATE UNIQUE INDEX IF NOT EXISTS "usersCodaEmailIdx" ON "users" ("email") WHERE "tenant" = 'coda' AND "email" IS NOT NULL;

CREATE TABLE IF NOT EXISTS "emailCodes" (
  "id" UUID PRIMARY KEY,
  "email" TEXT NOT NULL,
  "purpose" TEXT NOT NULL CHECK("purpose" IN ('register', 'resetPassword')),
  "codeHash" TEXT NOT NULL,
  "attempts" INTEGER NOT NULL DEFAULT 0,
  "consumed" BOOLEAN NOT NULL DEFAULT false,
  "expiresAt" TIMESTAMPTZ NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "sessions" (
  "id" TEXT PRIMARY KEY,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "tenant" TEXT NOT NULL CHECK("tenant" IN ('coda', 'siteA', 'siteB')),
  "sealed" TEXT NOT NULL,
  "revoked" BOOLEAN NOT NULL DEFAULT false,
  "expiresAt" TIMESTAMPTZ NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "loginFlows" (
  "id" TEXT PRIMARY KEY,
  "tenant" TEXT NOT NULL CHECK("tenant" IN ('coda', 'siteA', 'siteB')),
  "issuer" TEXT NOT NULL,
  "sealed" TEXT NOT NULL,
  "attempts" INTEGER NOT NULL DEFAULT 0,
  "expiresAt" TIMESTAMPTZ NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "oidcClients" (
  "clientId" TEXT PRIMARY KEY,
  "name" TEXT NOT NULL,
  "clientType" TEXT NOT NULL CHECK("clientType" IN ('confidential', 'public')),
  "secretHash" TEXT,
  "redirectUris" JSONB NOT NULL,
  "postLogoutRedirectUris" JSONB NOT NULL DEFAULT '[]'::jsonb,
  "allowedTenants" JSONB NOT NULL,
  "allowedScopes" JSONB NOT NULL,
  "defaultAudience" TEXT NOT NULL CHECK("defaultAudience" IN ('codaGateway', 'codaWorkbench', 'oidcUserinfo')),
  "allowedAudiences" JSONB NOT NULL,
  "requireConsent" BOOLEAN NOT NULL DEFAULT false,
  "enabled" BOOLEAN NOT NULL DEFAULT true,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "oidcConsents" (
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "clientId" TEXT NOT NULL REFERENCES "oidcClients"("clientId") ON DELETE CASCADE,
  "scope" TEXT NOT NULL,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY("userId", "clientId")
);

CREATE TABLE IF NOT EXISTS "oidcAuthCodes" (
  "codeHash" TEXT PRIMARY KEY,
  "clientId" TEXT NOT NULL REFERENCES "oidcClients"("clientId") ON DELETE CASCADE,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "sessionId" TEXT NOT NULL REFERENCES "sessions"("id") ON DELETE CASCADE,
  "tenant" TEXT NOT NULL CHECK("tenant" IN ('coda', 'siteA', 'siteB')),
  "redirectUri" TEXT NOT NULL,
  "scope" TEXT NOT NULL,
  "audience" TEXT NOT NULL CHECK("audience" IN ('codaGateway', 'codaWorkbench', 'oidcUserinfo')),
  "codeChallenge" TEXT NOT NULL,
  "nonce" TEXT,
  "familyId" UUID NOT NULL,
  "consumed" BOOLEAN NOT NULL DEFAULT false,
  "expiresAt" TIMESTAMPTZ NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS "oidcAuthCodesSessionIdx" ON "oidcAuthCodes" ("sessionId");

CREATE TABLE IF NOT EXISTS "oidcRefreshTokens" (
  "tokenHash" TEXT PRIMARY KEY,
  "familyId" UUID NOT NULL,
  "clientId" TEXT NOT NULL REFERENCES "oidcClients"("clientId") ON DELETE CASCADE,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "sessionId" TEXT NOT NULL REFERENCES "sessions"("id") ON DELETE CASCADE,
  "tenant" TEXT NOT NULL CHECK("tenant" IN ('coda', 'siteA', 'siteB')),
  "scope" TEXT NOT NULL,
  "audience" TEXT NOT NULL CHECK("audience" IN ('codaGateway', 'codaWorkbench', 'oidcUserinfo')),
  "state" TEXT NOT NULL CHECK("state" IN ('active', 'consumed', 'revoked')),
  "idleExpiresAt" TIMESTAMPTZ NOT NULL,
  "absoluteExpiresAt" TIMESTAMPTZ NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS "oidcRefreshFamilyIdx" ON "oidcRefreshTokens" ("familyId");
CREATE INDEX IF NOT EXISTS "oidcRefreshSessionIdx" ON "oidcRefreshTokens" ("sessionId");

CREATE TABLE IF NOT EXISTS "wallets" (
  "userId" UUID PRIMARY KEY REFERENCES "users"("id") ON DELETE CASCADE,
  "balance" BIGINT NOT NULL DEFAULT 0 CHECK("balance" >= 0),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "ledger" (
  "id" UUID PRIMARY KEY,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "type" TEXT NOT NULL CHECK("type" IN ('recharge', 'hold', 'settle', 'release', 'adjust', 'gift', 'expire')),
  "delta" BIGINT NOT NULL,
  "balanceAfter" BIGINT NOT NULL CHECK("balanceAfter" >= 0),
  "referenceType" TEXT NOT NULL,
  "referenceId" TEXT NOT NULL,
  "note" TEXT NOT NULL DEFAULT '',
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS "ledgerUserCreatedIdx" ON "ledger" ("userId", "createdAt" DESC);

CREATE TABLE IF NOT EXISTS "holds" (
  "id" UUID PRIMARY KEY,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "requestId" TEXT NOT NULL,
  "modelId" TEXT NOT NULL,
  "heldPoints" BIGINT NOT NULL CHECK("heldPoints" >= 0),
  "settledPoints" BIGINT,
  "state" TEXT NOT NULL CHECK("state" IN ('held', 'settled', 'released')),
  "priceSnapshot" JSONB NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE("userId", "requestId")
);

CREATE TABLE IF NOT EXISTS "usage" (
  "id" UUID PRIMARY KEY,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "tenant" TEXT NOT NULL CHECK("tenant" IN ('coda', 'siteA', 'siteB')),
  "requestId" TEXT NOT NULL,
  "modelId" TEXT NOT NULL,
  "mediaType" TEXT NOT NULL,
  "channelId" UUID,
  "inputTokens" INTEGER NOT NULL DEFAULT 0,
  "outputTokens" INTEGER NOT NULL DEFAULT 0,
  "pointsCharged" BIGINT NOT NULL DEFAULT 0,
  "platformSubsidyPoints" BIGINT NOT NULL DEFAULT 0,
  "state" TEXT NOT NULL CHECK("state" IN ('running', 'succeeded', 'failed', 'cancelled', 'unknown')),
  "sealedTask" TEXT,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE("userId", "requestId")
);

CREATE TABLE IF NOT EXISTS "modelPrices" (
  "modelId" TEXT PRIMARY KEY,
  "label" TEXT NOT NULL,
  "mediaType" TEXT NOT NULL CHECK("mediaType" IN ('text', 'image', 'video', 'audio', 'music')),
  "billingMode" TEXT NOT NULL CHECK("billingMode" IN ('tokens', 'perCall', 'perSecond')),
  "inputPointsPer1k" BIGINT NOT NULL DEFAULT 0 CHECK("inputPointsPer1k" >= 0),
  "outputPointsPer1k" BIGINT NOT NULL DEFAULT 0 CHECK("outputPointsPer1k" >= 0),
  "pointsPerCall" BIGINT NOT NULL DEFAULT 0 CHECK("pointsPerCall" >= 0),
  "pointsPerSecond" BIGINT NOT NULL DEFAULT 0 CHECK("pointsPerSecond" >= 0),
  "defaultMaxTokens" INTEGER NOT NULL DEFAULT 4096 CHECK("defaultMaxTokens" > 0),
  "enabled" BOOLEAN NOT NULL DEFAULT true,
  "specs" JSONB NOT NULL DEFAULT '{}'::jsonb,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "channels" (
  "id" UUID PRIMARY KEY,
  "name" TEXT NOT NULL,
  "baseUrl" TEXT NOT NULL,
  "sealedApiKey" TEXT NOT NULL,
  "models" JSONB NOT NULL,
  "weight" INTEGER NOT NULL DEFAULT 1 CHECK("weight" > 0),
  "priority" INTEGER NOT NULL DEFAULT 0,
  "downloadOrigins" JSONB NOT NULL DEFAULT '[]'::jsonb,
  "enabled" BOOLEAN NOT NULL DEFAULT true,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "rechargePackages" (
  "id" UUID PRIMARY KEY,
  "name" TEXT NOT NULL,
  "amountCents" BIGINT NOT NULL CHECK("amountCents" > 0),
  "points" BIGINT NOT NULL CHECK("points" > 0),
  "bonusPoints" BIGINT NOT NULL DEFAULT 0 CHECK("bonusPoints" >= 0),
  "enabled" BOOLEAN NOT NULL DEFAULT true,
  "sortOrder" INTEGER NOT NULL DEFAULT 0,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "orders" (
  "id" TEXT PRIMARY KEY,
  "userId" UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "packageId" UUID REFERENCES "rechargePackages"("id"),
  "amountCents" BIGINT NOT NULL CHECK("amountCents" > 0),
  "points" BIGINT NOT NULL CHECK("points" > 0),
  "payType" TEXT NOT NULL,
  "state" TEXT NOT NULL CHECK("state" IN ('pending', 'paid', 'expired', 'disputed')),
  "channelTradeNo" TEXT UNIQUE,
  "expiresAt" TIMESTAMPTZ NOT NULL,
  "paidAt" TIMESTAMPTZ,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "payNotifications" (
  "id" UUID PRIMARY KEY,
  "orderId" TEXT NOT NULL,
  "channelTradeNo" TEXT,
  "verified" BOOLEAN NOT NULL,
  "outcome" TEXT NOT NULL,
  "summary" JSONB NOT NULL,
  "ip" TEXT NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "musicPartnerFlows" (
  "id" TEXT PRIMARY KEY,
  "sessionId" TEXT NOT NULL,
  "sealed" TEXT NOT NULL,
  "expiresAt" TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS "musicPartnerBindings" (
  "id" TEXT PRIMARY KEY,
  "sealed" TEXT NOT NULL,
  "expiresAt" TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS "musicPartnerRevocations" (
  "id" TEXT PRIMARY KEY,
  "sealed" TEXT NOT NULL,
  "expiresAt" TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS "musicPartnerClosedSessions" (
  "id" TEXT PRIMARY KEY
);

CREATE TABLE IF NOT EXISTS "adminAudit" (
  "id" UUID PRIMARY KEY,
  "actorId" UUID NOT NULL REFERENCES "users"("id"),
  "targetType" TEXT NOT NULL,
  "targetId" TEXT NOT NULL,
  "beforeSummary" JSONB,
  "afterSummary" JSONB,
  "ip" TEXT NOT NULL,
  "createdAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);
