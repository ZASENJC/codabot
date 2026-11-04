ALTER TABLE "signingKeys" ADD COLUMN IF NOT EXISTS "notBefore" TIMESTAMPTZ NOT NULL DEFAULT now();

CREATE INDEX IF NOT EXISTS "oidcAuthCodesSessionIdx" ON "oidcAuthCodes" ("sessionId");

ALTER TABLE "musicPartnerFlows"
  ALTER COLUMN "expiresAt" TYPE TIMESTAMPTZ
  USING CASE
    WHEN pg_typeof("expiresAt")::text = 'bigint' THEN to_timestamp(("expiresAt"::text)::double precision / 1000.0)
    ELSE "expiresAt"::text::timestamptz
  END;

ALTER TABLE "musicPartnerBindings"
  ALTER COLUMN "expiresAt" TYPE TIMESTAMPTZ
  USING CASE
    WHEN pg_typeof("expiresAt")::text = 'bigint' THEN to_timestamp(("expiresAt"::text)::double precision / 1000.0)
    ELSE "expiresAt"::text::timestamptz
  END;

ALTER TABLE "musicPartnerRevocations"
  ALTER COLUMN "expiresAt" TYPE TIMESTAMPTZ
  USING CASE
    WHEN pg_typeof("expiresAt")::text = 'bigint' THEN to_timestamp(("expiresAt"::text)::double precision / 1000.0)
    ELSE "expiresAt"::text::timestamptz
  END;

UPDATE "oidcClients"
SET "allowedScopes" = '["openid", "profile", "email", "offline_access", "coda.workbench"]'::jsonb,
    "defaultAudience" = 'codaWorkbench',
    "allowedAudiences" = '["codaWorkbench"]'::jsonb,
    "updatedAt" = now()
WHERE "clientId" = 'codaWorkbench';
