CREATE INDEX IF NOT EXISTS "sessionsUserIdx" ON "sessions" ("userId");
CREATE INDEX IF NOT EXISTS "oidcAuthCodesUserIdx" ON "oidcAuthCodes" ("userId");
CREATE INDEX IF NOT EXISTS "oidcRefreshTokensUserIdx" ON "oidcRefreshTokens" ("userId");
CREATE INDEX IF NOT EXISTS "emailCodesActiveLookupIdx" ON "emailCodes" ("email", "purpose", "createdAt" DESC) WHERE "consumed" = false;
CREATE INDEX IF NOT EXISTS "usageOrphanRunningIdx" ON "usage" ("updatedAt" ASC) WHERE "state" = 'running' AND "sealedTask" IS NULL;
CREATE INDEX IF NOT EXISTS "holdsUserHeldIdx" ON "holds" ("userId") WHERE "state" = 'held';
CREATE INDEX IF NOT EXISTS "ordersUserPendingIdx" ON "orders" ("userId") WHERE "state" = 'pending';
