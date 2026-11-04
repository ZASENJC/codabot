ALTER TABLE "loginFlows" ADD COLUMN IF NOT EXISTS "userId" UUID REFERENCES "users"("id") ON DELETE CASCADE;
CREATE INDEX IF NOT EXISTS "loginFlowsUserIdx" ON "loginFlows" ("userId");
