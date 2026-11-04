UPDATE "oidcClients"
SET "allowedScopes" = '["openid", "profile", "email", "offline_access", "coda.workbench", "coda.gateway"]'::jsonb,
    "allowedAudiences" = '["codaWorkbench", "codaGateway"]'::jsonb,
    "updatedAt" = now()
WHERE "clientId" = 'codaWorkbench';
