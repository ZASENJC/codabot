CREATE INDEX IF NOT EXISTS "musicPartnerFlowsSessionIdx" ON "musicPartnerFlows" ("sessionId");
CREATE INDEX IF NOT EXISTS "musicPartnerFlowsExpiresIdx" ON "musicPartnerFlows" ("expiresAt");
CREATE INDEX IF NOT EXISTS "musicPartnerBindingsExpiresIdx" ON "musicPartnerBindings" ("expiresAt");
CREATE INDEX IF NOT EXISTS "musicPartnerRevocationsExpiresIdx" ON "musicPartnerRevocations" ("expiresAt");
