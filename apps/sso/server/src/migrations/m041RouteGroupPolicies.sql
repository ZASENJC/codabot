-- 三租户统一的分组路由策略（设计文档 §8、§9.1）：只收窄分组与模型可见性、修正端点声明与首选端点，不放宽上游授权。
CREATE TABLE IF NOT EXISTS "routeGroupPolicies" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('coda', 'siteA', 'siteB')),
  "groupKey" TEXT NOT NULL CHECK (length("groupKey") BETWEEN 1 AND 256),
  "billingGroupId" UUID REFERENCES "billingGroups"("id") ON DELETE CASCADE,
  "hidden" BOOLEAN NOT NULL DEFAULT false,
  "endpointMode" TEXT NOT NULL DEFAULT 'inherit' CHECK ("endpointMode" IN ('inherit', 'restrict', 'override')),
  "endpoints" TEXT[] NOT NULL DEFAULT '{}' CHECK ("endpoints" <@ ARRAY[
    'openai', 'openai-response', 'openai-response-compact', 'openai-completion', 'anthropic', 'gemini',
    'embeddings', 'gemini-embedding', 'jina-rerank', 'image-generation', 'image-edit',
    'audio-speech', 'audio-transcription', 'audio-translation', 'audio-generation',
    'openai-video', 'video-generation', 'music', 'moderation'
  ]::text[]),
  "preferredEndpoint" TEXT CHECK ("preferredEndpoint" IN ('openai', 'openai-response', 'openai-completion', 'anthropic', 'gemini')),
  "modelFilterMode" TEXT NOT NULL DEFAULT 'all' CHECK ("modelFilterMode" IN ('all', 'allow', 'deny')),
  "modelFilter" TEXT[] NOT NULL DEFAULT '{}' CHECK (cardinality("modelFilter") <= 2048),
  "note" TEXT CHECK ("note" IS NULL OR length("note") <= 512),
  "revision" BIGINT NOT NULL DEFAULT 1 CHECK ("revision" >= 1),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "groupKey"),
  CHECK (("tenant" = 'coda') = ("billingGroupId" IS NOT NULL)),
  CHECK ("tenant" <> 'coda' OR "groupKey" = "billingGroupId"::text),
  CHECK ("endpointMode" = 'inherit' OR cardinality("endpoints") > 0)
);

INSERT INTO "routeGroupPolicies" ("tenant", "groupKey", "hidden")
SELECT "tenant", "groupId", true FROM "siteGroups" WHERE "hidden" = true
ON CONFLICT DO NOTHING;

GRANT SELECT ON "routeGroupPolicies" TO "codaGateway";
