-- 分组 × 模型覆盖、站点分组模型观察目录、站点模型能力声明与站点运行参数（设计文档 §9.2–§9.5、§12 阶段 7）。

CREATE TABLE IF NOT EXISTS "routeGroupModelPolicies" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('coda', 'siteA', 'siteB')),
  "groupKey" TEXT NOT NULL CHECK (length("groupKey") BETWEEN 1 AND 256),
  "modelId" TEXT NOT NULL CHECK (length("modelId") BETWEEN 1 AND 256),
  "hidden" BOOLEAN NOT NULL DEFAULT false,
  "endpointMode" TEXT NOT NULL DEFAULT 'inherit' CHECK ("endpointMode" IN ('inherit', 'restrict', 'override')),
  "endpoints" TEXT[] NOT NULL DEFAULT '{}' CHECK ("endpoints" <@ ARRAY[
    'openai', 'openai-response', 'openai-response-compact', 'openai-completion', 'anthropic', 'gemini',
    'embeddings', 'gemini-embedding', 'jina-rerank', 'image-generation', 'image-edit',
    'audio-speech', 'audio-transcription', 'audio-translation', 'audio-generation',
    'openai-video', 'video-generation', 'music', 'moderation'
  ]::text[]),
  "preferredEndpoint" TEXT CHECK ("preferredEndpoint" IN ('openai', 'openai-response', 'openai-completion', 'anthropic', 'gemini')),
  "revision" BIGINT NOT NULL DEFAULT 1 CHECK ("revision" >= 1),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "groupKey", "modelId"),
  FOREIGN KEY ("tenant", "groupKey") REFERENCES "routeGroupPolicies"("tenant", "groupKey") ON DELETE CASCADE,
  CHECK (("endpointMode" = 'inherit') = (cardinality("endpoints") = 0)),
  CHECK ("endpointMode" = 'inherit' OR "preferredEndpoint" IS NULL OR "preferredEndpoint" = ANY("endpoints"))
);

GRANT SELECT ON "routeGroupModelPolicies" TO "codaGateway";

CREATE TABLE IF NOT EXISTS "siteGroupModels" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('siteA', 'siteB')),
  "groupId" TEXT NOT NULL CHECK (length("groupId") BETWEEN 1 AND 256),
  "modelId" TEXT NOT NULL CHECK (length("modelId") BETWEEN 1 AND 256),
  "declaredEndpoints" TEXT[] NOT NULL DEFAULT '{}' CHECK ("declaredEndpoints" <@ ARRAY[
    'openai', 'openai-response', 'openai-response-compact', 'openai-completion', 'anthropic', 'gemini',
    'embeddings', 'gemini-embedding', 'jina-rerank', 'image-generation', 'image-edit',
    'audio-speech', 'audio-transcription', 'audio-translation', 'audio-generation',
    'openai-video', 'video-generation', 'music', 'moderation'
  ]::text[]),
  "lastSeenAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "groupId", "modelId")
);

GRANT SELECT ("tenant", "groupId", "modelId", "declaredEndpoints", "lastSeenAt"),
      INSERT ("tenant", "groupId", "modelId", "declaredEndpoints", "lastSeenAt"),
      UPDATE ("declaredEndpoints", "lastSeenAt") ON "siteGroupModels" TO "codaGateway";

CREATE TABLE IF NOT EXISTS "siteModelDeclarations" (
  "tenant" TEXT NOT NULL CHECK ("tenant" IN ('siteA', 'siteB')),
  "modelId" TEXT NOT NULL CHECK (length("modelId") BETWEEN 1 AND 256 AND "modelId" !~ '[[:space:],]'),
  "spec" JSONB NOT NULL CHECK (
    jsonb_typeof("spec") = 'object'
    AND ("spec"->>'id') = "modelId"
    AND length(btrim(COALESCE("spec"->>'label', ''))) BETWEEN 1 AND 128
    AND (
      ("spec"->>'type' = 'text' AND "spec"->>'protocol' = 'openaiChatCompletions')
      OR ("spec"->>'type' = 'image' AND "spec"->>'protocol' = 'openaiImages')
      OR ("spec"->>'type' = 'video' AND "spec"->>'protocol' = 'newApiVideoAsync')
      OR ("spec"->>'type' = 'audio' AND ("spec"->>'protocol') IN ('openaiSpeech', 'newApiMusicAsync'))
    )
  ),
  "enabled" BOOLEAN NOT NULL DEFAULT true,
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY ("tenant", "modelId")
);

GRANT SELECT ON "siteModelDeclarations" TO "codaGateway";

CREATE TABLE IF NOT EXISTS "upstreamSiteSettings" (
  "tenant" TEXT PRIMARY KEY CHECK ("tenant" IN ('siteA', 'siteB')),
  "groupHeaders" TEXT[] NOT NULL DEFAULT ARRAY['X-Coda-Group', 'X-ToneAgent-Group']::text[] CHECK (
    cardinality("groupHeaders") BETWEEN 1 AND 2
    AND "groupHeaders" <@ ARRAY['X-Coda-Group', 'X-ToneAgent-Group']::text[]
    AND (cardinality("groupHeaders") < 2 OR "groupHeaders"[1] <> "groupHeaders"[2])
  ),
  "declaredModelsOnly" BOOLEAN NOT NULL DEFAULT false,
  "revision" BIGINT NOT NULL DEFAULT 1 CHECK ("revision" >= 1),
  "updatedAt" TIMESTAMPTZ NOT NULL DEFAULT now()
);

GRANT SELECT ON "upstreamSiteSettings" TO "codaGateway";
